use std::{collections::HashMap, sync::Arc};

use alloy::primitives::{Bytes, I256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    aave_v3::AaveV3BridgeAndSupplyTarget,
    address::Address,
    chain_type::ChainType,
    positions::{
        BaseWeightedPosition, Positions, TokenizedVaultPosition, TokenizedVaultPositionExt,
    },
};
use metrom_data_sources::traits::{
    Update,
    aave_v3::{AaveV3DataSource, AaveV3UpdateEvent},
    bridge::{BridgeDataSource, BridgeUpdateEvent},
};
use tracing::Instrument;

use crate::{
    db::UpdatedPositions,
    tasks::campaigns::process::{
        distribution_period::DistributionPeriod,
        distributor::{DistributablePosition, Distributor, FinalizedDistributionsBundle},
    },
    types::campaigns::{ProcessableCampaign, ProcessableTarget, ProcessableTargetedCampaign},
};

use super::super::{
    distribution_period::process_distribution_period, updates_processor::UpdatesProcessor,
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

enum UnifiedUpdate {
    Bridge(BridgeUpdateEvent),
    Supply(AaveV3UpdateEvent),
}

#[derive(Clone)]
struct BridgeAndSupplyPosition {
    pub id: Bytes,
    pub owner: Address,
    pub supplied: I256,
    pub bridged: I256,
}

#[allow(clippy::from_over_into)]
impl Into<Vec<BaseWeightedPosition>> for BridgeAndSupplyPosition {
    fn into(self) -> Vec<BaseWeightedPosition> {
        let mut bridge_id = self.id.to_vec();
        bridge_id.push(0u8);

        let mut supply_id = self.id.to_vec();
        supply_id.push(1u8);

        vec![
            BaseWeightedPosition::new_maybe_negative(
                bridge_id.into(),
                self.owner,
                self.bridged,
                None,
            ),
            BaseWeightedPosition::new_maybe_negative(
                supply_id.into(),
                self.owner,
                self.supplied,
                None,
            ),
        ]
    }
}

type BridgeAndSupplyPositionPositions = Positions<BridgeAndSupplyPosition>;

impl TokenizedVaultPositionExt for BridgeAndSupplyPosition {
    fn id(&self) -> &Bytes {
        &self.id
    }

    fn resolved(&self, _: &TokenizedVaultPosition, _: U256) -> Self {
        self.clone()
    }

    fn vault_id(&self) -> Option<&Bytes> {
        None
    }
}

impl DistributablePosition<AaveV3BridgeAndSupplyTarget> for BridgeAndSupplyPosition {
    fn owner(&self) -> metrom_commons::types::address::Address {
        // both bridge and supply positions are owned by the same owner, so it's the same
        self.owner
    }

    fn active_weight(
        &self,
        _: &ProcessableTargetedCampaign<AaveV3BridgeAndSupplyTarget>,
    ) -> anyhow::Result<U256> {
        // active_weight() already returns a non-negative number, so no need to normalize further
        let valid_bridged = self.bridged.max(I256::ZERO);
        let valid_supplied = self.supplied.max(I256::ZERO);
        let active_weight = valid_bridged.min(valid_supplied);
        active_weight
            .try_into()
            .with_context(|| format!("Could not convert active weight {active_weight} to i256"))
    }
}

struct Processor(pub Distributor<AaveV3BridgeAndSupplyTarget, BridgeAndSupplyPosition>);

impl Processor {
    pub async fn new(
        chain_type: ChainType,
        campaign: ProcessableTargetedCampaign<AaveV3BridgeAndSupplyTarget>,
        distribution_period: DistributionPeriod,
        positions: BridgeAndSupplyPositionPositions,
    ) -> Self {
        Self(
            Distributor::new(chain_type, campaign, distribution_period, positions, None)
                .in_current_span()
                .await,
        )
    }
}

impl UpdatesProcessor<AaveV3BridgeAndSupplyTarget, BridgeAndSupplyPosition, UnifiedUpdate>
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
                        position.bridged += event.delta;
                    }
                    None => {
                        positions.insert_base(BridgeAndSupplyPosition {
                            id,
                            owner: event.account,
                            bridged: event.delta,
                            supplied: I256::ZERO,
                        });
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
                            position.supplied += delta;
                        }
                        None => {
                            positions.insert_base(BridgeAndSupplyPosition {
                                id,
                                owner,
                                bridged: I256::ZERO,
                                supplied: delta,
                            });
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
        FinalizedDistributionsBundle<AaveV3BridgeAndSupplyTarget, BridgeAndSupplyPosition>,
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
    to_timestamp: NaiveDateTime,
    mut campaign: ProcessableTargetedCampaign<AaveV3BridgeAndSupplyTarget>,
    bridge_data_source: &dyn BridgeDataSource,
    aave_v3_data_source: &dyn AaveV3DataSource,
) -> anyhow::Result<()> {
    let positions: BridgeAndSupplyPositionPositions = if campaign.updated_at.is_some() {
        let positions = db
            .get_campaign_base_weighted_positions(chain_type, chain_id, campaign.id)
            .in_current_span()
            .await?;

        let mut resolved_positions = HashMap::new();
        for position in positions.into_iter() {
            let entry = resolved_positions.entry(position.owner).or_insert_with(|| {
                BridgeAndSupplyPosition {
                    id: position.id.slice(0..position.id.len() - 1),
                    owner: position.owner,
                    bridged: I256::ZERO,
                    supplied: I256::ZERO,
                }
            });

            if position.id.ends_with(&[0u8]) {
                entry.bridged += position.weight();
            } else {
                entry.supplied += position.weight();
            }
        }

        let resolved_positions: Vec<BridgeAndSupplyPosition> =
            resolved_positions.into_values().collect();
        resolved_positions.into()
    } else {
        campaign.updated_at = Some(campaign.from);
        vec![].into()
    };

    let distribution_period = process_distribution_period(&campaign, to_timestamp)?;

    if distribution_period.duration == 0.0 {
        tracing::info!("Empty range for campaign, skipping processing cycle");
        return Ok(());
    }

    let market_address = campaign.target.aave_v3_market;
    let collateral_address = campaign.target.aave_v3_collateral;

    let mut updates_processor = Box::new(
        Processor::new(chain_type, campaign, distribution_period, positions)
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

    for update in updates.into_iter() {
        updates_processor.process_update(update)?;
    }

    let finalized_updates_bundle = updates_processor.finalize()?;

    let mut updated_positions: Vec<BaseWeightedPosition> = vec![];
    for position in finalized_updates_bundle.positions.standalone.into_values() {
        let base_positions: Vec<BaseWeightedPosition> = position.into();
        updated_positions.extend(base_positions.into_iter());
    }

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
        UpdatedPositions::BaseWeighted(updated_positions.into()),
        finalized_updates_bundle.kpi_measurement,
    )
    .in_current_span()
    .await
}
