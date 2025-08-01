use std::sync::Arc;

use alloy::primitives::U256;
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address,
    chain_type::ChainType,
    liquity_v2::LiquityV2Target,
    positions::{BaseWeightedPosition, BaseWeightedPositions},
    updates::{LiquityV2MintedDebtUpdateEvent, Update},
};
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

use crate::{
    db::UpdatedPositions,
    protocols_subgraph_registry::ProtocolsSubgraphRegistry,
    tasks::campaigns::process::{distributor::ProcessedKpi, liquity_v2::process_kpi},
    types::campaigns::{ProcessableCampaign, ProcessableTarget, ProcessableTargetedCampaign},
};

use super::super::{
    distribution_period::{DistributionPeriod, process_distribution_period},
    distributor::{DistributablePosition, Distributor, FinalizedDistributionsBundle},
    updates_processor::UpdatesProcessor,
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

impl DistributablePosition<LiquityV2Target> for BaseWeightedPosition {
    fn owner(&self) -> Address {
        self.owner
    }

    fn active_weight(
        &self,
        _: &ProcessableTargetedCampaign<LiquityV2Target>,
    ) -> anyhow::Result<U256> {
        Ok(self.weight)
    }
}

struct Processor(pub Distributor<LiquityV2Target, BaseWeightedPosition>);

impl Processor {
    pub async fn new(
        campaign: ProcessableTargetedCampaign<LiquityV2Target>,
        distribution_period: DistributionPeriod,
        positions: BaseWeightedPositions,
        processed_kpi: ProcessedKpi,
    ) -> Self {
        Self(
            Distributor::new(
                campaign,
                distribution_period,
                positions,
                Some(processed_kpi),
            )
            .in_current_span()
            .await,
        )
    }
}

impl UpdatesProcessor<LiquityV2Target, BaseWeightedPosition, LiquityV2MintedDebtUpdateEvent>
    for Processor
{
    fn process_update(
        &mut self,
        update: Update<LiquityV2MintedDebtUpdateEvent>,
    ) -> anyhow::Result<()> {
        self.0.distribute(update.timestamp)?;

        let positions = self.0.positions();

        match update.event {
            LiquityV2MintedDebtUpdateEvent::DebtChange {
                position_id,
                owner,
                delta,
            } => {
                match positions.base_position_by_id(&position_id) {
                    Some(position) => {
                        let absolute_delta: U256 = delta.abs().try_into()?;
                        if delta.is_negative() {
                            position.weight = position
                                .weight
                                .checked_sub(absolute_delta)
                                .context("Negative delta")?;
                        } else {
                            position.weight += absolute_delta;
                        }
                    }
                    None => {
                        let resolved_delta: U256 = delta.try_into().with_context(|| {
                            format!(
                                "Negative delta for new position with id {position_id} for owner {owner}",
                            )
                        })?;

                        positions.insert_base(BaseWeightedPosition {
                            id: position_id,
                            owner,
                            weight: resolved_delta,
                            tokenized_vault_id: None,
                        });
                    }
                };
            }
            LiquityV2MintedDebtUpdateEvent::TroveTransfer { position_id, to } => {
                if let Some(position) = positions.base_position_by_id(&position_id) {
                    position.owner = to;
                }
            }
        }

        Ok(())
    }

    fn finalize(
        self,
    ) -> anyhow::Result<FinalizedDistributionsBundle<LiquityV2Target, BaseWeightedPosition>> {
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
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    mut campaign: ProcessableTargetedCampaign<LiquityV2Target>,
    resolver_client: Arc<ResolverClient>,
    protocols_sugbraph_registry: Arc<ProtocolsSubgraphRegistry>,
) -> anyhow::Result<()> {
    let liquity_v2_subgraph_client =
        protocols_sugbraph_registry.try_get_liquity_v2(campaign.target.brand.clone())?;

    let positions = if campaign.updated_at.is_some() {
        db.get_campaign_base_weighted_positions(chain_type, chain_id, campaign.id)
            .in_current_span()
            .await?
    } else {
        let campaign_activation_block = resolver_client
            .resolve_block_at(chain_type, chain_id, campaign.from)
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

    let collateral_address = campaign.target.collateral_address;

    let processed_kpi = process_kpi(
        db.clone(),
        chain_type,
        chain_id,
        campaign.target.brand.clone(),
        collateral_address,
        distribution_period,
        campaign.specification.as_ref(),
        false,
    )
    .in_current_span()
    .await?;

    let mut updates_processor = Box::new(
        Processor::new(campaign, distribution_period, positions, processed_kpi)
            .in_current_span()
            .await,
    );

    let updates = liquity_v2_subgraph_client
        .fetch_minted_debt_updates_in_range(
            distribution_period.from,
            distribution_period.to,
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
            target: ProcessableTarget::LiquityV2Debt(finalized_updates_bundle.campaign.target),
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
