use std::sync::Arc;

use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        address::Address,
        campaign_target::{AaveV3Target, CampaignTarget},
        chain_type::ChainType,
        positions::{BaseWeightedPosition, BaseWeightedPositions, Positions},
        specification::{Distribution, KpiGoal, Specification},
    },
};
use metrom_data_sources::traits::{
    Update,
    aave_v3::{AaveV3DataSource, AaveV3UpdateEvent},
};
use metrom_resolver_client::ResolverClient;

use crate::{
    constants::DURATION_7_MINUTES_AND_A_HALF_SECONDS,
    tasks::campaigns::process::{
        ProcessedWhitelistAndBlacklist,
        distributor::{Distributor, ProcessedKpi},
        enforce_data_source_ready, process_whitelist_and_blacklist,
    },
    types::campaigns::{
        Campaign, CampaignProcessor, DistributablePosition, DistributionPeriod, KpiMeasurement,
        ProcessCampaignContext, ProcessedBundle, StoreableCampaignTarget, UpdatesProcessor,
    },
    utils::f64_to_ppm,
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[derive(Clone, Copy)]
pub enum AaveV3Action {
    Supply,
    Borrow,
}

impl DistributablePosition<AaveV3Target, 1> for BaseWeightedPosition {
    fn weights(&self, _: &Campaign, _: &AaveV3Target, _: [U256; 1]) -> anyhow::Result<[U256; 1]> {
        Ok([self.virtual_weight()])
    }
}

struct Processor {
    distributor: Distributor<AaveV3Target, 1, BaseWeightedPosition>,
}

impl Processor {
    #[allow(clippy::too_many_arguments)]
    pub async fn new(
        chain_type: ChainType,
        campaign: Campaign,
        target: AaveV3Target,
        distribution_period: DistributionPeriod,
        positions: BaseWeightedPositions,
        processed_kpi: Option<ProcessedKpi>,
        whitelist: Option<Vec<Address>>,
        blacklist: Option<Vec<Address>>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            distributor: Distributor::new(
                chain_type,
                campaign,
                target,
                distribution_period,
                // just one partition, i.e. no partitioning supported for this campaign type
                [U256_1_000_000],
                positions,
                processed_kpi,
                whitelist,
                blacklist,
            )
            .await?,
        })
    }
}

impl UpdatesProcessor<AaveV3Target, 1, BaseWeightedPosition, AaveV3UpdateEvent> for Processor {
    fn process(&mut self, update: Update<AaveV3UpdateEvent>) -> anyhow::Result<()> {
        self.distributor.distribute(update.timestamp)?;

        let positions = self.distributor.positions();

        match update.event {
            AaveV3UpdateEvent::LiquidityChange {
                position_id,
                owner,
                delta,
                ..
            } => {
                match positions.base_position_by_id(&position_id) {
                    Some(position) => {
                        position.apply_weight_delta_no_negative_weight(delta)?;
                    }
                    None => {
                        let resolved_delta: U256 = delta.try_into().with_context(|| {
                            format!(
                                "Negative delta for new position with id {position_id} for owner {owner}",
                            )
                        })?;

                        positions.insert_base_position(BaseWeightedPosition::new_non_negative(
                            position_id,
                            owner,
                            resolved_delta,
                            None,
                        ));
                    }
                };
            }
        }

        Ok(())
    }

    fn finalize(self) -> anyhow::Result<ProcessedBundle> {
        self.distributor.finalize()
    }
}

impl StoreableCampaignTarget for AaveV3Target {
    fn wrap_for_update(self) -> Option<CampaignTarget> {
        None
    }
}

#[async_trait::async_trait]
impl CampaignProcessor<AaveV3Action> for AaveV3Target {
    async fn process(
        self,
        action_selector: AaveV3Action,
        context: ProcessCampaignContext,
    ) -> anyhow::Result<ProcessedBundle> {
        let ProcessCampaignContext {
            chain_type,
            chain_id,
            data_sources_registry,
            distribution_period,
            mut campaign,
            db,
            resolver_client,
            additional_whitelist,
            additional_blacklist,
        } = context;

        let data_source = data_sources_registry
            .try_get_aave_v3(chain_type, chain_id, &self.brand)
            .with_context(|| {
                format!(
                    "Could not get Aave v3 data source for brand {} in chain with type {} and id {}",
                    &self.brand, chain_type, chain_id
                )
            })?;

        enforce_data_source_ready(data_source, distribution_period.to, "Aave v3", &self.brand)
            .await?;

        if distribution_period.needs_initialization {
            campaign.updated_at = Some(campaign.from);
        };

        let market_address = self.market;
        let collateral_address = self.collateral;

        let processed_kpi = process_kpi(
            db.clone(),
            chain_type,
            chain_id,
            self.brand.clone(),
            market_address,
            collateral_address,
            distribution_period,
            campaign.specification.as_ref(),
            action_selector,
        )
        .await?;

        let ProcessedWhitelistAndBlacklist {
            whitelist,
            blacklist,
        } = process_whitelist_and_blacklist(
            campaign.specification.as_ref(),
            additional_whitelist.clone(),
            additional_blacklist.clone(),
        );

        let campaign_id = campaign.id;

        if data_source.supports_fetch_updates_in_range() {
            process_events_campaign(
                chain_type,
                chain_id,
                data_source,
                db,
                resolver_client,
                distribution_period,
                self,
                campaign,
                processed_kpi,
                whitelist,
                blacklist,
                action_selector,
            )
            .await
            .with_context(|| {
                format!("Could not process realtime events campaign with id {campaign_id}")
            })
        } else {
            process_no_events_campaign(
                chain_type,
                chain_id,
                data_source,
                resolver_client,
                distribution_period,
                self,
                campaign,
                processed_kpi,
                whitelist,
                blacklist,
                action_selector,
            )
            .await
            .with_context(|| format!("Could not process no events campaign with id {campaign_id}"))
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn process_events_campaign(
    chain_type: ChainType,
    chain_id: i32,
    data_source: &dyn AaveV3DataSource,
    db: Arc<Db>,
    resolver_client: Arc<ResolverClient>,
    distribution_period: DistributionPeriod,
    target: AaveV3Target,
    campaign: Campaign,
    processed_kpi: ProcessedKpi,
    whitelist: Option<Vec<Address>>,
    blacklist: Option<Vec<Address>>,
    action_selector: AaveV3Action,
) -> anyhow::Result<ProcessedBundle> {
    let positions: Positions<BaseWeightedPosition> = if !distribution_period.needs_initialization {
        db.get_campaign_base_weighted_positions(chain_type, chain_id, campaign.id)
            .await?
            .into()
    } else {
        let campaign_activation_block = resolver_client
            .resolve_block_at(chain_type, chain_id, campaign.from)
            .await?;

        match action_selector {
            AaveV3Action::Supply => {
                data_source
                    .fetch_supply_positions_at_block(
                        campaign_activation_block.number,
                        target.market,
                        target.collateral,
                    )
                    .await?
            }
            AaveV3Action::Borrow => {
                data_source
                    .fetch_debt_positions_at_block(
                        campaign_activation_block.number,
                        target.market,
                        target.collateral,
                    )
                    .await?
            }
        }
    };

    let market_address = target.market;
    let collateral_address = target.collateral;

    let mut processor = Processor::new(
        chain_type,
        campaign,
        target,
        distribution_period,
        positions,
        Some(processed_kpi),
        whitelist,
        blacklist,
    )
    .await?;

    let updates = match action_selector {
        AaveV3Action::Borrow => data_source.fetch_debt_updates_in_range(
            distribution_period.from,
            distribution_period.to,
            market_address,
            collateral_address,
        ),
        AaveV3Action::Supply => data_source.fetch_supply_updates_in_range(
            distribution_period.from,
            distribution_period.to,
            market_address,
            collateral_address,
        ),
    }
    .await?;

    for update in updates.into_iter() {
        processor.process(update)?;
    }

    processor.finalize()
}

#[allow(clippy::too_many_arguments)]
async fn process_no_events_campaign(
    chain_type: ChainType,
    chain_id: i32,
    data_source: &dyn AaveV3DataSource,
    resolver_client: Arc<ResolverClient>,
    distribution_period: DistributionPeriod,
    target: AaveV3Target,
    campaign: Campaign,
    processed_kpi: ProcessedKpi,
    whitelist: Option<Vec<Address>>,
    blacklist: Option<Vec<Address>>,
    action_selector: AaveV3Action,
) -> anyhow::Result<ProcessedBundle> {
    // Here we use a mechanism to avoid temporary data source interruprions to mess up the campaign's distributions.
    // With realtime events we don't have this issue, because as soon as the data source comes back, we can simply
    // fetch the events that happened "meanwhile" and replay the pool's history, not losing anything.
    // If we can't use events though, and we just fetch spot positions, and the data source goes away for any period of
    // time, we would lose that period of time. As such, we need to have a sort of maximum time cutoff to subdivide this
    // lost time and fetch positions state there, "in between".

    let mut distributor = Distributor::new(
        chain_type,
        campaign,
        target,
        distribution_period,
        [U256_1_000_000],
        vec![].into(), // this will be set later on
        Some(processed_kpi),
        whitelist,
        blacklist,
    )
    .await?;

    loop {
        let current_updated_at = distributor.campaign().updated_at.with_context(|| {
            format!(
                "No update at is set for campaign with id {}",
                distributor.campaign().id
            )
        })?;

        let new_updated_at = (current_updated_at + DURATION_7_MINUTES_AND_A_HALF_SECONDS)
            .min(distribution_period.to);

        let block = resolver_client
            .resolve_block_at(chain_type, chain_id, new_updated_at)
            .await
            .with_context(|| format!("Could not resolve block at timestamp {new_updated_at}"))?;
        let block = block.number;

        let positions = match action_selector {
            AaveV3Action::Supply => {
                let target = distributor.target();
                data_source
                    .fetch_supply_positions_at_block(block, target.market, target.collateral)
                    .await?
            }
            AaveV3Action::Borrow => {
                let target = distributor.target();
                data_source
                    .fetch_debt_positions_at_block(block, target.market, target.collateral)
                    .await?
            }
        };

        distributor.set_positions(positions);
        distributor.distribute(new_updated_at)?;
        distributor.campaign().updated_at = Some(new_updated_at);

        if new_updated_at == distribution_period.to {
            break;
        }
    }

    distributor.finalize()
}

// TODO: part of this function is the same as the one used for AMM pool liquidity and Liquity v2.
// Consider extracting the common logic in a third function.
#[allow(clippy::too_many_arguments)]
pub async fn process_kpi(
    db: Arc<Db>,
    chain_type: ChainType,
    chain_id: i32,
    brand: String,
    market: Address,
    collateral: Address,
    distribution_period: DistributionPeriod,
    specification: Option<&Specification>,
    action: AaveV3Action,
) -> anyhow::Result<ProcessedKpi> {
    if let Some(specification) = specification
        && let Some(ref distribution) = specification.distribution
        && let Distribution::Kpi(kpi) = distribution
    {
        let goal_reached_percentage = reached_goal_percentage(
            db.clone(),
            &kpi.goal,
            chain_type,
            chain_id,
            brand,
            market,
            collateral,
            distribution_period,
            action,
        )
        .await?;

        let minimum_payout_percentage = kpi.minimum_payout_percentage.unwrap_or(0.0);
        let kpi_bound_percentage = 1.0 - minimum_payout_percentage;
        let kpi_reached_percentage = kpi_bound_percentage * goal_reached_percentage.clamp(0.0, 1.0);
        let distributable_percentage =
            f64_to_ppm(minimum_payout_percentage + kpi_reached_percentage);

        Ok(ProcessedKpi {
            measurement: Some(KpiMeasurement {
                from: distribution_period.from,
                to: distribution_period.to,
                percentage: goal_reached_percentage,
            }),
            distributable_percentage,
        })
    } else {
        Ok(ProcessedKpi {
            measurement: None,
            distributable_percentage: U256_1_000_000,
        })
    }
}

// TODO: part of this function is the same as the one used for AMM pool liquidity.
// Consider extracting the common logic in a third function.
#[allow(clippy::too_many_arguments)]
async fn reached_goal_percentage(
    db: Arc<Db>,
    goal: &KpiGoal,
    chain_type: ChainType,
    chain_id: i32,
    brand: String,
    market: Address,
    collateral: Address,
    distribution_period: DistributionPeriod,
    action: AaveV3Action,
) -> anyhow::Result<f64> {
    Ok(match goal {
        KpiGoal::RangePoolTvl {
            lower_usd_target,
            upper_usd_target,
        } => {
            let average_measurement = db
                .get_average_aave_v3_collateral_measurement_in_range(
                    chain_type,
                    chain_id,
                    brand,
                    market,
                    collateral,
                    distribution_period.from,
                    distribution_period.to,
                )
                .await?;

            if let Some(average_measurement) = average_measurement {
                let total_range = upper_usd_target - lower_usd_target;
                let measurement = match action {
                    AaveV3Action::Supply => average_measurement.usd_supply,
                    AaveV3Action::Borrow => average_measurement.usd_debt,
                };
                let reached_range = measurement - lower_usd_target;
                reached_range / total_range
            } else {
                // Something went wrong here, as there is no average measurement... we
                // just distribute everything to LPs as a fallback
                1.0
            }
        }
    })
}
