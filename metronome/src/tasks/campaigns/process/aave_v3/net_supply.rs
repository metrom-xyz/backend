use std::sync::Arc;

use alloy::primitives::Bytes;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    aave_v3::AaveV3Target,
    address::Address,
    chain_type::ChainType,
    positions::{BaseWeightedPosition, BaseWeightedPositions, Positions},
};
use metrom_data_sources::traits::{
    Update,
    aave_v3::{AaveV3DataSource, AaveV3UpdateEvent},
};
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

use crate::{
    db::UpdatedPositions,
    tasks::campaigns::process::{
        ProcessedWhitelistAndBlacklist,
        aave_v3::{AaveV3Action, process_kpi},
        distribution_period::DistributionPeriod,
        distributor::{Distributor, FinalizedDistributionsBundle, ProcessedKpi},
        process_whitelist_and_blacklist,
    },
    types::campaigns::{ProcessableCampaign, ProcessableTarget, ProcessableTargetedCampaign},
};

use super::super::{
    distribution_period::process_distribution_period, updates_processor::UpdatesProcessor,
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

struct Processor(pub Distributor<AaveV3Target, BaseWeightedPosition>);

impl Processor {
    pub async fn new(
        chain_type: ChainType,
        campaign: ProcessableTargetedCampaign<AaveV3Target>,
        distribution_period: DistributionPeriod,
        positions: BaseWeightedPositions,
        processed_kpi: ProcessedKpi,
        whitelist: Option<Vec<Address>>,
        blacklist: Option<Vec<Address>>,
    ) -> Self {
        Self(
            Distributor::new(
                chain_type,
                campaign,
                distribution_period,
                positions,
                Some(processed_kpi),
                whitelist,
                blacklist,
            )
            .in_current_span()
            .await,
        )
    }
}

impl UpdatesProcessor<AaveV3Target, BaseWeightedPosition, AaveV3UpdateEvent> for Processor {
    fn process_update(&mut self, update: Update<AaveV3UpdateEvent>) -> anyhow::Result<()> {
        self.0.distribute(update.timestamp)?;

        let positions = self.0.positions();

        match update.event {
            AaveV3UpdateEvent::LiquidityChange {
                position_id: _,
                owner,
                delta,
                debt,
            } => {
                let id: Bytes = owner.as_slice().to_vec().into();
                let delta = if debt { -delta } else { delta };

                match positions.base_position_by_id(&id) {
                    Some(position) => {
                        position.apply_weight_delta_allowing_negative_weight(delta);
                    }
                    None => {
                        positions.insert_base(BaseWeightedPosition::new_maybe_negative(
                            id, owner, delta, None,
                        ));
                    }
                };
            }
        }

        Ok(())
    }

    fn finalize(
        self,
    ) -> anyhow::Result<FinalizedDistributionsBundle<AaveV3Target, BaseWeightedPosition>> {
        let finalized_bundle = self.0.finalize()?;

        Ok(FinalizedDistributionsBundle {
            campaign: finalized_bundle.campaign,
            distributions: finalized_bundle.distributions,
            kpi_measurement: finalized_bundle.kpi_measurement,
            positions: finalized_bundle.positions,
        })
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn process_aave_v3_net_supply_campaign(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    mut campaign: ProcessableTargetedCampaign<AaveV3Target>,
    resolver_client: Arc<ResolverClient>,
    data_source: &dyn AaveV3DataSource,
    additional_whitelist_items: Option<Vec<Address>>,
    additional_blacklist_items: Option<Vec<Address>>,
) -> anyhow::Result<()> {
    let positions: Positions<BaseWeightedPosition> = if campaign.updated_at.is_some() {
        db.get_campaign_base_weighted_positions(chain_type, chain_id, campaign.id)
            .in_current_span()
            .await?
            .into()
    } else {
        let campaign_activation_block = resolver_client
            .resolve_block_at(chain_type, chain_id, campaign.from)
            .await?;

        let positions = data_source
            .fetch_net_positions_at_block(
                campaign_activation_block.number,
                campaign.target.market,
                campaign.target.collateral,
            )
            .in_current_span()
            .await?;

        campaign.updated_at = Some(campaign.from);

        positions
    };

    let distribution_period = process_distribution_period(&campaign, to_timestamp)?;

    if distribution_period.duration == 0.0 {
        tracing::info!("Empty range for campaign, skipping processing cycle");
        return Ok(());
    }

    let market_address = campaign.target.market;
    let collateral_address = campaign.target.collateral;

    let ProcessedWhitelistAndBlacklist {
        whitelist,
        blacklist,
    } = process_whitelist_and_blacklist(
        campaign.specification.as_ref(),
        additional_whitelist_items,
        additional_blacklist_items,
    );

    let processed_kpi = process_kpi(
        db.clone(),
        chain_type,
        chain_id,
        campaign.target.brand.clone(),
        market_address,
        collateral_address,
        distribution_period,
        campaign.specification.as_ref(),
        AaveV3Action::NetSupply,
    )
    .in_current_span()
    .await?;

    let mut updates_processor = Box::new(
        Processor::new(
            chain_type,
            campaign,
            distribution_period,
            positions,
            processed_kpi,
            whitelist,
            blacklist,
        )
        .in_current_span()
        .await,
    );

    let updates = data_source
        .fetch_updates_in_range(
            distribution_period.from,
            distribution_period.to,
            market_address,
            collateral_address,
        )
        .in_current_span()
        .await?;

    for update in updates.into_iter() {
        updates_processor.process_update(update)?;
    }

    let finalized_updates_bundle = updates_processor.finalize()?;

    db.save_processed_campaign(
        chain_type,
        chain_id,
        ProcessableCampaign {
            id: finalized_updates_bundle.campaign.id,
            from: finalized_updates_bundle.campaign.from,
            to: finalized_updates_bundle.campaign.to,
            target: ProcessableTarget::AaveV3NetSupply(finalized_updates_bundle.campaign.target),
            specification: finalized_updates_bundle.campaign.specification,
            updated_at: finalized_updates_bundle.campaign.updated_at,
            distributables: finalized_updates_bundle.campaign.distributables,
        },
        finalized_updates_bundle.distributions,
        UpdatedPositions::BaseWeighted(finalized_updates_bundle.positions),
        finalized_updates_bundle.kpi_measurement,
    )
    .in_current_span()
    .await
}
