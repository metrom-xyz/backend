use std::sync::Arc;

use alloy::primitives::{I256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address,
    chain_type::ChainType,
    gmx_v1::GmxV1Target,
    positions::{BaseWeightedPosition, BaseWeightedPositions, Positions, TokenizedVaultPosition},
};
use metrom_data_sources::traits::{
    BaseUpdateEvent, Update, alm::TokenizedVaultUpdateEvent, gmx_v1::GmxV1DataSource,
};
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

use crate::{
    db::UpdatedPositions,
    tasks::campaigns::process::{
        ProcessedWhitelistAndBlacklist, distribution_period::process_distribution_period,
        process_whitelist_and_blacklist, updates_processor::UpdatesProcessor,
    },
    types::campaigns::{ProcessableCampaign, ProcessableTarget, ProcessableTargetedCampaign},
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

use super::{
    distribution_period::DistributionPeriod,
    distributor::{DistributablePosition, Distributor, FinalizedDistributionsBundle},
};

impl DistributablePosition<GmxV1Target> for BaseWeightedPosition {
    fn owner(&self) -> Address {
        self.owner
    }

    fn active_weight(
        &self,
        _campaign: &ProcessableTargetedCampaign<GmxV1Target>,
    ) -> anyhow::Result<U256> {
        Ok(self.virtual_weight())
    }
}

#[allow(unused)]
pub struct GmxV1LiquidityUpdatesProcessor(Distributor<GmxV1Target, BaseWeightedPosition>);

impl GmxV1LiquidityUpdatesProcessor {
    pub async fn new(
        chain_type: ChainType,
        campaign: ProcessableTargetedCampaign<GmxV1Target>,
        distribution_period: DistributionPeriod,
        positions: BaseWeightedPositions,
        whitelist: Option<Vec<Address>>,
        blacklist: Option<Vec<Address>>,
    ) -> Self {
        Self(
            Distributor::new(
                chain_type,
                campaign,
                distribution_period,
                positions,
                // No KPI is supported for GMX v1 campaigns
                None,
                whitelist,
                blacklist,
            )
            .in_current_span()
            .await,
        )
    }
}

impl UpdatesProcessor<GmxV1Target, BaseWeightedPosition, BaseUpdateEvent>
    for GmxV1LiquidityUpdatesProcessor
{
    fn process_update(&mut self, update: Update<BaseUpdateEvent>) -> anyhow::Result<()> {
        self.0.distribute(update.timestamp)?;

        let positions = self.0.positions();

        match update.event {
            BaseUpdateEvent::LiquidityChange {
                position_id,
                owner,
                delta,
                tokenized_vault_id,
            } => match positions.base_position_by_id(&position_id) {
                Some(position) => {
                    position.apply_weight_delta_no_negative_weight(delta)?;
                }
                None => {
                    let resolved_delta: U256 = delta
                        .try_into()
                        .context("Negative delta for new position")?;

                    positions.insert_base(BaseWeightedPosition::new_non_negative(
                        position_id,
                        owner,
                        resolved_delta,
                        tokenized_vault_id,
                    ));
                }
            },
            BaseUpdateEvent::LiquidityTransfer { from, to, amount } => {
                let signed_amount = I256::from_raw(amount);

                match positions.base_position_by_id(&from.into()) {
                    None => {
                        return Err(anyhow::anyhow!(
                            "No source position owned by {from} while processing a liquidity transfer event"
                        ));
                    }
                    Some(position) => {
                        position.apply_weight_delta_no_negative_weight(-signed_amount)?;
                    }
                }

                let to_bytes = to.into();
                match positions.base_position_by_id(&to_bytes) {
                    Some(position) => {
                        position.apply_weight_delta_no_negative_weight(signed_amount)?;
                    }
                    None => {
                        positions.insert_base(BaseWeightedPosition::new_non_negative(
                            to_bytes, to, amount, None,
                        ));
                    }
                };
            }
            BaseUpdateEvent::TokenizedVault(event) => match event {
                TokenizedVaultUpdateEvent::LiquidityChange {
                    vault_id,
                    owner,
                    delta,
                } => {
                    if let Some(tokenized_vault) = positions.tokenized_vault_by_id(&vault_id) {
                        if let Some(position) = tokenized_vault.position_by_owner(&owner) {
                            let absolute_delta: U256 = delta.abs().try_into()?;
                            if delta.is_negative() {
                                position.shares = position
                                        .shares
                                        .checked_sub(absolute_delta)
                                        .with_context(|| {
                                            format!(
                                                "Tried to burn more than allowed on tokenized vault position for owner {owner}"
                                            )
                                        })?;
                            } else {
                                position.shares += absolute_delta;
                            }
                        } else {
                            let resolved_delta: U256 = delta.try_into().with_context(|| {
                                format!("Negative delta for new ALM position for owner {owner}")
                            })?;

                            tokenized_vault.insert_position(TokenizedVaultPosition {
                                owner,
                                shares: resolved_delta,
                                vault_id,
                            });
                        }
                    }
                }
                TokenizedVaultUpdateEvent::LiquidityTransfer {
                    vault_id,
                    owner,
                    to,
                    amount,
                } => {
                    if let Some(tokenized_vault) = positions.tokenized_vault_by_id(&vault_id) {
                        if let Some(position) = tokenized_vault.position_by_owner(&owner) {
                            position.shares -= amount;
                        } else {
                            return Err(anyhow::anyhow!(
                                "No source position owned by {owner} while processing a liquidity transfer event"
                            ));
                        }

                        if let Some(position) = tokenized_vault.position_by_owner(&to) {
                            position.shares += amount;
                        } else {
                            tokenized_vault.insert_position(TokenizedVaultPosition {
                                owner: to,
                                shares: amount,
                                vault_id,
                            });
                        }
                    }
                }
            },
        }

        Ok(())
    }

    fn finalize(
        self,
    ) -> anyhow::Result<FinalizedDistributionsBundle<GmxV1Target, BaseWeightedPosition>> {
        self.0.finalize()
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn process_gmx_v1_liquidity_campaign(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    mut campaign: ProcessableTargetedCampaign<GmxV1Target>,
    resolver_client: Arc<ResolverClient>,
    data_source: &dyn GmxV1DataSource,
    additional_whitelist_items: Option<Vec<Address>>,
    additional_blacklist_items: Option<Vec<Address>>,
) -> anyhow::Result<()> {
    let positions: Positions<BaseWeightedPosition> = if campaign.updated_at.is_some() {
        db.get_campaign_base_weighted_positions(chain_type, chain_id, campaign.id)
            .in_current_span()
            .await?
            .into()
    } else {
        tracing::info!("Activating campaign with id {}", campaign.id);

        let campaign_activation_block = resolver_client
            .resolve_block_at(chain_type, chain_id, campaign.from)
            .await?;

        let positions = data_source
            .fetch_positions_at_block(campaign_activation_block.number)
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

    let ProcessedWhitelistAndBlacklist {
        whitelist,
        blacklist,
    } = process_whitelist_and_blacklist(
        campaign.specification.as_ref(),
        additional_whitelist_items,
        additional_blacklist_items,
    );

    let mut updates_processor = GmxV1LiquidityUpdatesProcessor::new(
        chain_type,
        campaign,
        distribution_period,
        positions,
        whitelist,
        blacklist,
    )
    .in_current_span()
    .await;

    let updates = data_source
        .fetch_updates_in_range(distribution_period.from, distribution_period.to)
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
            target: ProcessableTarget::GmxV1Liquidity(finalized_updates_bundle.campaign.target),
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
