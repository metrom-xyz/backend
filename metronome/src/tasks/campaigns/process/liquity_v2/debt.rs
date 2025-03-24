use std::{collections::hash_map::Entry, sync::Arc};

use alloy::primitives::{Address, Bytes, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    liquity_v2::LiquityV2Target,
    positions::LiquityV2DebtPosition,
    updates::{LiquityV2MintedDebtUpdateEvent, Update},
};
use tracing::Instrument;

use crate::{
    constants::ONE_MILLION,
    db::UpdatedPositions,
    protocols_subgraph_registry::ProtocolsSubgraphRegistry,
    types::campaigns::{ProcessableCampaign, ProcessableTarget, ProcessableTargetedCampaign},
};

use super::super::{
    distribution_period::{process_distribution_period, DistributionPeriod},
    distributor::{DistributablePosition, Distributor, FinalizedDistributionsBundle, ProcessedKpi},
    updates_processor::UpdatesProcessor,
};

#[cfg_attr(test, mockall_double::double)]
use metrom_commons::subgraphs::blocks::BlocksSubgraphClient;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

impl DistributablePosition<LiquityV2Target> for LiquityV2DebtPosition {
    type Id = Bytes;

    fn id(&self) -> Self::Id {
        self.id.clone()
    }

    fn owner(&self) -> Address {
        self.owner
    }

    fn active_weight(
        &self,
        _: &ProcessableTargetedCampaign<LiquityV2Target>,
    ) -> anyhow::Result<U256> {
        Ok(self.debt)
    }
}

struct Processor(pub Distributor<LiquityV2Target, LiquityV2DebtPosition>);

impl Processor {
    pub async fn new(
        campaign: ProcessableTargetedCampaign<LiquityV2Target>,
        distribution_period: DistributionPeriod,
        positions: Vec<LiquityV2DebtPosition>,
    ) -> Self {
        Self(
            Distributor::new(
                campaign,
                distribution_period,
                positions,
                ProcessedKpi {
                    distributable_percentage: ONE_MILLION,
                    measurement: None,
                },
            )
            .in_current_span()
            .await,
        )
    }
}

impl UpdatesProcessor<LiquityV2Target, LiquityV2DebtPosition, LiquityV2MintedDebtUpdateEvent>
    for Processor
{
    fn process_update(
        &mut self,
        update: Update<LiquityV2MintedDebtUpdateEvent>,
    ) -> anyhow::Result<()> {
        self.0.distribute(update.timestamp)?;

        match update.event {
            LiquityV2MintedDebtUpdateEvent::DebtChange {
                position_id,
                owner,
                delta,
            } => {
                match self.0.position(position_id.clone()) {
                    Entry::Occupied(mut entry) => {
                        let position = entry.get_mut();
                        let absolute_delta: U256 = delta.abs().try_into()?;
                        if delta.is_negative() {
                            position.debt = position
                                .debt
                                .checked_sub(absolute_delta)
                                .context("Negative delta")?;
                        } else {
                            position.debt += absolute_delta;
                        }
                    }
                    Entry::Vacant(entry) => {
                        let resolved_delta: U256 = delta
                            .try_into()
                            .context("Negative delta for new position")?;

                        entry.insert(LiquityV2DebtPosition {
                            id: position_id,
                            owner,
                            debt: resolved_delta,
                        });
                    }
                };
            }
            LiquityV2MintedDebtUpdateEvent::TroveTransfer { position_id, to } => {
                if let Entry::Occupied(entry) = self.0.position(position_id) {
                    entry.into_mut().owner = to;
                }
            }
        }

        Ok(())
    }

    fn finalize(
        self,
    ) -> anyhow::Result<FinalizedDistributionsBundle<LiquityV2Target, LiquityV2DebtPosition>> {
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
pub async fn process_liquity_v2_debt_campaign(
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    mut campaign: ProcessableTargetedCampaign<LiquityV2Target>,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    protocols_sugbraph_registry: Arc<ProtocolsSubgraphRegistry>,
) -> anyhow::Result<()> {
    let liquity_v2_subgraph_client =
        protocols_sugbraph_registry.try_get_liquity_v2(campaign.target.brand.clone())?;

    let positions = if campaign.updated_at.is_some() {
        db.get_campaign_liquity_v2_debt_positions(chain_id, campaign.id)
            .in_current_span()
            .await?
    } else {
        let campaign_activation_block = blocks_subgraph_client
            .fetch_block_at(campaign.from)
            .in_current_span()
            .await?;

        let positions = liquity_v2_subgraph_client
            .fetch_minted_debt_positions_at_block(
                campaign_activation_block.number,
                campaign.target.collateral_address,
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

    let collateral = campaign.target.collateral_address;

    let mut updates_processor = Box::new(
        Processor::new(campaign, distribution_period, positions)
            .in_current_span()
            .await,
    );

    let updates = liquity_v2_subgraph_client
        .fetch_minted_debt_updates_in_range(
            distribution_period.from,
            distribution_period.to,
            collateral,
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
            target: ProcessableTarget::LiquityV2Debt(finalized_updates_bundle.campaign.target),
            specification: finalized_updates_bundle.campaign.specification,
            updated_at: finalized_updates_bundle.campaign.updated_at,
            distributables: finalized_updates_bundle.campaign.distributables,
        },
        finalized_updates_bundle.distributions,
        UpdatedPositions::LiquityV2Debt(finalized_updates_bundle.positions),
        finalized_updates_bundle.kpi_measurement,
    )
    .in_current_span()
    .await
}
