use std::sync::Arc;

use alloy::primitives::{Address, Bytes, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    positions::{BaseWeightedPosition, BaseWeightedPositions},
    updates::{AmpedSizeChangeEvent, Update},
};
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;
use crate::{
    db::UpdatedPositions,
    protocols_subgraph_registry::ProtocolsSubgraphRegistry,
    tasks::campaigns::process::{
        distribution_period::process_distribution_period, updates_processor::UpdatesProcessor,
    },
    types::campaigns::{ProcessableCampaign, ProcessableTarget, ProcessableTargetedCampaign},
};

use super::{
    distribution_period::DistributionPeriod,
    distributor::{
        DistributablePosition, DistributablePositions, Distributor, FinalizedDistributionsBundle,
    },
};

impl DistributablePosition<Address> for BaseWeightedPosition {
    type Id = Address;

    fn id(&self) -> Self::Id {
        self.owner
    }

    fn owner(&self) -> Address {
        self.owner
    }

    fn active_weight(
        &self,
        _campaign: &ProcessableTargetedCampaign<Address>,
    ) -> anyhow::Result<U256> {
        Ok(self.weight)
    }
}

impl DistributablePositions<Address> for BaseWeightedPositions {
    type Position = BaseWeightedPosition;

    fn resolved(&mut self) -> Vec<&Self::Position> {
        self.as_ref_vec()
    }
}

#[allow(unused)]
pub struct AmpedLiquidityUpdatesProcessor(Distributor<Address, BaseWeightedPositions>);

impl AmpedLiquidityUpdatesProcessor {
    pub async fn new(
        campaign: ProcessableTargetedCampaign<Address>,
        distribution_period: DistributionPeriod,
        positions: BaseWeightedPositions,
    ) -> Self {
        Self(
            Distributor::new(
                campaign,
                distribution_period,
                positions,
                // No KPI is supported for Amped campaigns
                None,
            )
            .in_current_span()
            .await,
        )
    }
}

impl UpdatesProcessor<Address, BaseWeightedPositions, AmpedSizeChangeEvent>
    for AmpedLiquidityUpdatesProcessor
{
    fn process_update(&mut self, update: Update<AmpedSizeChangeEvent>) -> anyhow::Result<()> {
        self.0.distribute(update.timestamp)?;

        let positions = self.0.positions();

        let event = update.event;
        let owner_bytes: Bytes = event.owner.0 .0.into();

        match positions.by_id(&owner_bytes) {
            Some(position) => {
                let absolute_delta: U256 =
                    event.delta.abs().try_into().context("Negative delta")?;
                if event.delta.is_negative() {
                    position.weight =
                        position
                            .weight
                            .checked_sub(absolute_delta)
                            .with_context(|| {
                                format!(
                                    "Tried to burn more than allowed on position owned by {}",
                                    event.owner
                                )
                            })?;
                } else {
                    position.weight += absolute_delta;
                }
            }
            None => {
                let resolved_delta: U256 = event
                    .delta
                    .try_into()
                    .context("Negative delta for new position")?;

                positions.insert(BaseWeightedPosition {
                    id: owner_bytes,
                    owner: event.owner,
                    weight: resolved_delta,
                });
            }
        }

        Ok(())
    }

    fn finalize(
        self,
    ) -> anyhow::Result<FinalizedDistributionsBundle<Address, BaseWeightedPositions>> {
        self.0.finalize()
    }
}

pub async fn process_amped_liquidity_campaign(
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    mut campaign: ProcessableTargetedCampaign<Address>,
    resolver_client: Arc<ResolverClient>,
    protocols_subgraph_registry: Arc<ProtocolsSubgraphRegistry>,
) -> anyhow::Result<()> {
    let amped_subgraph_client = protocols_subgraph_registry.try_get_amped()?;

    let positions = if campaign.updated_at.is_some() {
        db.get_campaign_base_weighted_positions(chain_id, campaign.id)
            .in_current_span()
            .await?
    } else {
        tracing::info!("Activating campaign with id {}", campaign.id);

        let campaign_activation_block = resolver_client
            .resolve_block_at(chain_id, campaign.from)
            .await?;

        let amped_positions = amped_subgraph_client
            .fetch_positions_at_block(campaign_activation_block.number, campaign.target)
            .in_current_span()
            .await?;

        campaign.updated_at = Some(campaign.from);

        let mut positions = Vec::with_capacity(amped_positions.0.len());
        for (_, amped_position) in amped_positions.0.into_iter() {
            positions.push(BaseWeightedPosition {
                id: amped_position.id,
                owner: amped_position.owner,
                weight: amped_position.weight,
            })
        }

        positions.into()
    };

    let distribution_period = process_distribution_period(&campaign, to_timestamp)?;

    if distribution_period.duration == 0.0 {
        tracing::info!("Empty range for campaign, skipping processing cycle");
        return Ok(());
    }

    let campaign_collateral = campaign.target;

    let mut updates_processor =
        AmpedLiquidityUpdatesProcessor::new(campaign, distribution_period, positions)
            .in_current_span()
            .await;

    let updates = amped_subgraph_client
        .fetch_updates_in_range(
            distribution_period.from,
            distribution_period.to,
            campaign_collateral,
        )
        .in_current_span()
        .await?;

    for update in updates.into_iter() {
        updates_processor.process_update(update)?;
    }

    let finalized_updates_bundle = updates_processor.finalize()?;

    db.save_processed_campaign(
        chain_id,
        ProcessableCampaign {
            id: finalized_updates_bundle.campaign.id,
            from: finalized_updates_bundle.campaign.from,
            to: finalized_updates_bundle.campaign.to,
            target: ProcessableTarget::AmpedLiquidity(finalized_updates_bundle.campaign.target),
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
