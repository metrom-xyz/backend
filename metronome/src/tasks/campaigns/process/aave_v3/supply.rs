use std::sync::Arc;

use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        address::Address,
        campaign_target::{AaveV3SupplyTarget, CampaignTarget},
        chain_type::ChainType,
        positions::{BaseWeightedPosition, BaseWeightedPositions, Positions},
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
        ProcessedWhitelistAndBlacklist, distributor::Distributor, enforce_data_source_ready,
        process_whitelist_and_blacklist,
    },
    types::campaigns::{
        Campaign, CampaignProcessor, DistributablePosition, DistributionPeriod, FixedAprData,
        ProcessCampaignContext, ProcessableCampaignTarget, ProcessedBundle, UpdatesProcessor,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

impl DistributablePosition<AaveV3SupplyTarget, 1> for BaseWeightedPosition {
    fn weights(
        &self,
        _: &Campaign,
        _: &AaveV3SupplyTarget,
        _: [U256; 1],
    ) -> anyhow::Result<[U256; 1]> {
        Ok([self.virtual_weight()])
    }
}

struct Processor {
    distributor: Distributor<AaveV3SupplyTarget, 1, BaseWeightedPosition>,
}

impl Processor {
    #[allow(clippy::too_many_arguments)]
    pub async fn new(
        chain_type: ChainType,
        chain_id: i32,
        db: Arc<Db>,
        campaign: Campaign,
        target: AaveV3SupplyTarget,
        distribution_period: DistributionPeriod,
        positions: BaseWeightedPositions,
        fixed_apr_data: Option<FixedAprData>,
        whitelist: Option<Vec<Address>>,
        blacklist: Option<Vec<Address>>,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            distributor: Distributor::new(
                chain_type,
                chain_id,
                db,
                campaign,
                target,
                distribution_period,
                // just one partition, i.e. no partitioning supported for this campaign type
                [U256_1_000_000],
                positions,
                fixed_apr_data,
                whitelist,
                blacklist,
            )
            .await?,
        })
    }
}

impl UpdatesProcessor<AaveV3SupplyTarget, 1, BaseWeightedPosition, AaveV3UpdateEvent>
    for Processor
{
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

#[async_trait::async_trait]
impl ProcessableCampaignTarget for AaveV3SupplyTarget {
    fn wrap_for_update(self) -> Option<CampaignTarget> {
        None
    }

    async fn kpi_measurement(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        db: Arc<Db>,
        distribution_period: &DistributionPeriod,
    ) -> anyhow::Result<Option<f64>> {
        Ok(db
            .get_average_aave_v3_collateral_measurement_in_range(
                chain_type,
                chain_id,
                self.0.brand.clone(),
                self.0.market,
                self.0.collateral,
                distribution_period.from,
                distribution_period.to,
            )
            .await?
            .map(|measurement| measurement.usd_supply))
    }
}

#[async_trait::async_trait]
impl CampaignProcessor for AaveV3SupplyTarget {
    async fn process(self, context: ProcessCampaignContext) -> anyhow::Result<ProcessedBundle> {
        let ProcessCampaignContext {
            chain_type,
            chain_id,
            data_sources_registry,
            distribution_period,
            mut campaign,
            db,
            resolver_client,
            fixed_apr_data,
            additional_whitelist,
            additional_blacklist,
        } = context;

        let data_source = data_sources_registry
            .try_get_aave_v3(chain_type, chain_id, &self.0.brand)
            .with_context(|| {
                format!(
                    "Could not get Aave v3 data source for brand {} in chain with type {} and id {}",
                    &self.0.brand, chain_type, chain_id
                )
            })?;

        enforce_data_source_ready(
            data_source,
            distribution_period.to,
            "Aave v3",
            &self.0.brand,
        )
        .await?;

        if distribution_period.needs_initialization {
            campaign.updated_at = Some(campaign.from);
        };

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
                db,
                data_source,
                resolver_client,
                distribution_period,
                self,
                campaign,
                fixed_apr_data,
                whitelist,
                blacklist,
            )
            .await
            .with_context(|| {
                format!("Could not process realtime events campaign with id {campaign_id}")
            })
        } else {
            process_no_events_campaign(
                chain_type,
                chain_id,
                db,
                data_source,
                resolver_client,
                distribution_period,
                self,
                campaign,
                fixed_apr_data,
                whitelist,
                blacklist,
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
    db: Arc<Db>,
    data_source: &dyn AaveV3DataSource,
    resolver_client: Arc<ResolverClient>,
    distribution_period: DistributionPeriod,
    target: AaveV3SupplyTarget,
    campaign: Campaign,
    fixed_apr_data: Option<FixedAprData>,
    whitelist: Option<Vec<Address>>,
    blacklist: Option<Vec<Address>>,
) -> anyhow::Result<ProcessedBundle> {
    let positions: Positions<BaseWeightedPosition> = if !distribution_period.needs_initialization {
        db.get_campaign_base_weighted_positions(chain_type, chain_id, campaign.id)
            .await?
            .into()
    } else {
        let campaign_activation_block = resolver_client
            .resolve_block_at(chain_type, chain_id, campaign.from)
            .await?;

        data_source
            .fetch_supply_positions_at_block(
                campaign_activation_block.number,
                target.0.market,
                target.0.collateral,
            )
            .await?
    };

    let market_address = target.0.market;
    let collateral_address = target.0.collateral;

    let mut processor = Processor::new(
        chain_type,
        chain_id,
        db,
        campaign,
        target,
        distribution_period,
        positions,
        fixed_apr_data,
        whitelist,
        blacklist,
    )
    .await?;

    let updates = data_source
        .fetch_supply_updates_in_range(
            processor.distributor.distribution_period.from,
            processor.distributor.distribution_period.to,
            market_address,
            collateral_address,
        )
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
    db: Arc<Db>,
    data_source: &dyn AaveV3DataSource,
    resolver_client: Arc<ResolverClient>,
    distribution_period: DistributionPeriod,
    target: AaveV3SupplyTarget,
    campaign: Campaign,
    fixed_apr_data: Option<FixedAprData>,
    whitelist: Option<Vec<Address>>,
    blacklist: Option<Vec<Address>>,
) -> anyhow::Result<ProcessedBundle> {
    // Here we use a mechanism to avoid temporary data source interruprions to mess up the campaign's distributions.
    // With realtime events we don't have this issue, because as soon as the data source comes back, we can simply
    // fetch the events that happened "meanwhile" and replay the pool's history, not losing anything.
    // If we can't use events though, and we just fetch spot positions, and the data source goes away for any period of
    // time, we would lose that period of time. As such, we need to have a sort of maximum time cutoff to subdivide this
    // lost time and fetch positions state there, "in between".

    let mut distributor = Distributor::new(
        chain_type,
        chain_id,
        db,
        campaign,
        target,
        distribution_period,
        [U256_1_000_000],
        vec![].into(), // this will be set later on
        fixed_apr_data,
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
            .min(distributor.distribution_period.to);

        let block = resolver_client
            .resolve_block_at(chain_type, chain_id, new_updated_at)
            .await
            .with_context(|| format!("Could not resolve block at timestamp {new_updated_at}"))?;
        let block = block.number;

        let target = distributor.target();
        let positions = data_source
            .fetch_supply_positions_at_block(block, target.0.market, target.0.collateral)
            .await?;

        distributor.set_positions(positions);
        distributor.distribute(new_updated_at)?;
        distributor.campaign().updated_at = Some(new_updated_at);

        if new_updated_at == distributor.distribution_period.to {
            break;
        }
    }

    distributor.finalize()
}
