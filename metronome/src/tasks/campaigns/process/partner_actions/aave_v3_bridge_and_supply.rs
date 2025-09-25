use std::sync::Arc;

use alloy::primitives::{Bytes, I256, U256};
use metrom_commons::types::{
    aave_v3::AaveV3BridgeAndSupplyTarget,
    address::Address,
    chain_type::ChainType,
    positions::{BridgedWeightedPosition, BridgedWeightedPositions},
};
use metrom_data_sources::traits::{
    Update,
    aave_v3::{AaveV3DataSource, AaveV3UpdateEvent},
    bridge::{BridgeDataSource, BridgeUpdateEvent},
};
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

use crate::{
    db::UpdatedPositions,
    tasks::campaigns::process::{
        DistributionPeriod, ProcessedWhitelistAndBlacklist,
        distributor::{DistributablePosition, Distributor, FinalizedDistributionsBundle},
        process_whitelist_and_blacklist,
    },
    types::campaigns::{ProcessableCampaign, ProcessableTarget, ProcessableTargetedCampaign},
};

use super::super::updates_processor::UpdatesProcessor;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

enum UnifiedUpdate {
    Bridge(BridgeUpdateEvent),
    Supply(AaveV3UpdateEvent),
}

impl DistributablePosition<AaveV3BridgeAndSupplyTarget> for BridgedWeightedPosition {
    fn owner(&self) -> metrom_commons::types::address::Address {
        self.owner
    }

    fn active_weight(
        &self,
        campaign: &ProcessableTargetedCampaign<AaveV3BridgeAndSupplyTarget>,
    ) -> anyhow::Result<U256> {
        Ok(self.weight(campaign.target.boosting_factor))
    }
}

struct Processor(pub Distributor<AaveV3BridgeAndSupplyTarget, BridgedWeightedPosition>);

impl Processor {
    pub async fn new(
        chain_type: ChainType,
        campaign: ProcessableTargetedCampaign<AaveV3BridgeAndSupplyTarget>,
        distribution_period: DistributionPeriod,
        positions: BridgedWeightedPositions,
        whitelist: Option<Vec<Address>>,
        blacklist: Option<Vec<Address>>,
    ) -> Self {
        Self(
            Distributor::new(
                chain_type,
                campaign,
                distribution_period,
                positions,
                None,
                whitelist,
                blacklist,
            )
            .in_current_span()
            .await,
        )
    }
}

impl UpdatesProcessor<AaveV3BridgeAndSupplyTarget, BridgedWeightedPosition, UnifiedUpdate>
    for Processor
{
    fn process_update(&mut self, update: Update<UnifiedUpdate>) -> anyhow::Result<()> {
        self.0.distribute(update.timestamp)?;

        let positions = self.0.positions();

        match update.event {
            UnifiedUpdate::Bridge(event) => {
                let id: Bytes = event.account.as_slice().to_vec().into();

                match positions.base_position_by_id(&id) {
                    Some(position) => {
                        position.apply_bridge_delta(event.delta);
                    }
                    None => {
                        positions.insert_base(BridgedWeightedPosition::new(
                            event.account.into(),
                            event.account,
                            event.delta,
                            I256::ZERO,
                            I256::ZERO,
                        ));
                    }
                };
            }
            UnifiedUpdate::Supply(event) => match event {
                AaveV3UpdateEvent::LiquidityChange {
                    position_id: _,
                    owner,
                    delta,
                    ..
                } => {
                    let id: Bytes = owner.as_slice().to_vec().into();

                    match positions.base_position_by_id(&id) {
                        Some(position) => {
                            position.apply_supply_delta(delta);
                        }
                        None => {
                            positions.insert_base(BridgedWeightedPosition::new(
                                owner.into(),
                                owner,
                                I256::ZERO,
                                I256::ZERO,
                                delta,
                            ));
                        }
                    };
                }
            },
        }

        Ok(())
    }

    fn finalize(
        self,
    ) -> anyhow::Result<
        FinalizedDistributionsBundle<AaveV3BridgeAndSupplyTarget, BridgedWeightedPosition>,
    > {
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
pub async fn process_aave_v3_bridge_and_supply_campaign(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    distribution_period: DistributionPeriod,
    mut campaign: ProcessableTargetedCampaign<AaveV3BridgeAndSupplyTarget>,
    resolver_client: Arc<ResolverClient>,
    bridge_data_source: &dyn BridgeDataSource,
    aave_v3_data_source: &dyn AaveV3DataSource,
    additional_whitelist_items: Option<Vec<Address>>,
    additional_blacklist_items: Option<Vec<Address>>,
) -> anyhow::Result<()> {
    let positions: BridgedWeightedPositions = if !distribution_period.needs_initialization {
        db.get_campaign_bridged_weighted_positions(chain_type, chain_id, campaign.id)
            .in_current_span()
            .await?
            .into()
    } else {
        let campaign_activation_block = resolver_client
            .resolve_block_at(chain_type, chain_id, campaign.from)
            .await?;

        let raw_positions = aave_v3_data_source
            .fetch_supply_positions_at_block(
                campaign_activation_block.number,
                campaign.target.aave_v3_market,
                campaign.target.aave_v3_collateral,
            )
            .in_current_span()
            .await?;

        let mut positions = vec![];

        for raw_position in raw_positions.standalone.into_values() {
            let supplied = raw_position.weight();

            positions.push(BridgedWeightedPosition::new(
                raw_position.owner.into(),
                raw_position.owner,
                I256::ZERO,
                I256::ZERO,
                supplied,
            ));
        }

        campaign.updated_at = Some(campaign.from);

        positions.into()
    };

    tracing::info!(
        "Distribution period's from: {}, campaign's last updated at: {:?}",
        distribution_period.from,
        campaign.updated_at
    );

    let market_address = campaign.target.aave_v3_market;
    let collateral_address = campaign.target.aave_v3_collateral;

    let ProcessedWhitelistAndBlacklist {
        whitelist,
        blacklist,
    } = process_whitelist_and_blacklist(
        campaign.specification.as_ref(),
        additional_whitelist_items.clone(),
        additional_blacklist_items.clone(),
    );

    let mut updates_processor = Box::new(
        Processor::new(
            chain_type,
            campaign,
            distribution_period,
            positions,
            whitelist,
            blacklist,
        )
        .in_current_span()
        .await,
    );

    let mut updates: Vec<Update<UnifiedUpdate>> = bridge_data_source
        .fetch_updates_in_range(
            distribution_period.from,
            distribution_period.to,
            collateral_address,
        )
        .in_current_span()
        .await?
        .into_iter()
        .map(|update| Update {
            id: update.id,
            timestamp: update.timestamp,
            event: UnifiedUpdate::Bridge(update.event),
        })
        .collect();

    updates.extend(
        aave_v3_data_source
            .fetch_supply_updates_in_range(
                distribution_period.from,
                distribution_period.to,
                market_address,
                collateral_address,
            )
            .in_current_span()
            .await?
            .into_iter()
            .map(|update| Update {
                id: update.id,
                timestamp: update.timestamp,
                event: UnifiedUpdate::Supply(update.event),
            }),
    );
    updates.sort_by_key(|update| update.id);

    tracing::info!(
        "First update event's timestamp: {:?}, distribution's from: {:?}",
        updates.first().map(|update| update.timestamp),
        distribution_period.from,
    );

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
            target: ProcessableTarget::AaveV3BridgeAndSupply(
                finalized_updates_bundle.campaign.target,
            ),
            specification: finalized_updates_bundle.campaign.specification,
            updated_at: finalized_updates_bundle.campaign.updated_at,
            distributables: finalized_updates_bundle.campaign.distributables,
        },
        finalized_updates_bundle.distributions,
        UpdatedPositions::BridgedWeighted(finalized_updates_bundle.positions),
        additional_whitelist_items,
        additional_blacklist_items,
        finalized_updates_bundle.kpi_measurement,
    )
    .in_current_span()
    .await
}
