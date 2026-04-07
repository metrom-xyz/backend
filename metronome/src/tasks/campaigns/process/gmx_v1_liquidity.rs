use std::sync::Arc;

use alloy::primitives::{I256, U256};
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        campaign_target::{CampaignTarget, GmxV1Target},
        chain_type::ChainType,
        positions::{BaseWeightedPosition, Positions},
    },
};
use metrom_data_sources::traits::{
    BaseUpdateEvent, Update, tokenized_vault::TokenizedVaultUpdateEvent,
};

use crate::{
    tasks::campaigns::process::{
        ProcessedWhitelistAndBlacklist, enforce_data_source_ready, process_whitelist_and_blacklist,
    },
    types::campaigns::{
        Campaign, CampaignProcessor, DistributablePosition, DistributionPeriod,
        ProcessCampaignContext, ProcessableCampaignTarget, ProcessedBundle, UpdatesProcessor,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

use super::distributor::Distributor;

impl DistributablePosition<GmxV1Target, 1> for BaseWeightedPosition {
    fn weights(&self, _: &Campaign, _: &GmxV1Target, _: [U256; 1]) -> anyhow::Result<[U256; 1]> {
        Ok([self.virtual_weight()])
    }
}

impl UpdatesProcessor<GmxV1Target, 1, BaseWeightedPosition, BaseUpdateEvent>
    for Distributor<GmxV1Target, 1, BaseWeightedPosition>
{
    fn process(&mut self, update: Update<BaseUpdateEvent>) -> anyhow::Result<()> {
        self.distribute(update.timestamp)?;

        let positions = self.positions();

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

                    positions.insert_base_position(BaseWeightedPosition::new_non_negative(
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
                        positions.insert_base_position(BaseWeightedPosition::new_non_negative(
                            to_bytes, to, amount, None,
                        ));
                    }
                };
            }
            BaseUpdateEvent::TokenizedVault(event) => {
                match event {
                    TokenizedVaultUpdateEvent::LiquidityChange {
                        vault_id,
                        owner,
                        delta,
                    } => {
                        if let Some(tokenized_vault) = positions.tokenized_vault_by_id(&vault_id) {
                            tokenized_vault.apply_shares_delta(owner, delta).with_context(|| format!("Could not apply shares delta on tokenized vault with id {}", vault_id))?;
                        }
                    }
                    TokenizedVaultUpdateEvent::LiquidityTransfer {
                        vault_id,
                        owner,
                        to,
                        amount,
                    } => {
                        if let Some(tokenized_vault) = positions.tokenized_vault_by_id(&vault_id) {
                            tokenized_vault.apply_shares_delta(owner, -amount)?;
                            tokenized_vault.apply_shares_delta(to, amount)?;
                        }
                    }
                }
            }
        }

        Ok(())
    }

    fn finalize(self) -> anyhow::Result<ProcessedBundle> {
        self.finalize()
    }
}

#[async_trait::async_trait]
impl ProcessableCampaignTarget for GmxV1Target {
    fn wrap_for_update(self) -> Option<CampaignTarget> {
        None
    }

    async fn kpi_measurement(
        &self,
        _: ChainType,
        _: i32,
        _: Arc<Db>,
        _: &DistributionPeriod,
    ) -> anyhow::Result<Option<f64>> {
        // KPI not supported
        Ok(None)
    }
}

#[async_trait::async_trait]
impl CampaignProcessor for GmxV1Target {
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
            .try_get_gmx_v1(chain_type, chain_id, &self.brand)
            .with_context(|| {
                format!(
                    "Could not get GMX v1 data source for brand {} for campaign with id {}",
                    &self.brand, campaign.id
                )
            })?;

        enforce_data_source_ready(data_source, distribution_period.to, "GMX v1", &self.brand)
            .await?;

        let positions: Positions<BaseWeightedPosition> =
            if !distribution_period.needs_initialization {
                db.get_campaign_base_weighted_positions(chain_type, chain_id, campaign.id)
                    .await?
                    .into()
            } else {
                tracing::info!("Activating campaign with id {}", campaign.id);

                let campaign_activation_block = resolver_client
                    .resolve_block_at(chain_type, chain_id, campaign.from)
                    .await?;

                let positions = data_source
                    .fetch_positions_at_block(campaign_activation_block.number)
                    .await?;

                campaign.updated_at = Some(campaign.from);

                positions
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

        let mut distributor = Distributor::new(
            chain_type,
            chain_id,
            db.clone(),
            campaign,
            self,
            distribution_period,
            // just one partition, i.e. no partitioning supported for this campaign type
            [U256_1_000_000],
            positions,
            fixed_apr_data,
            whitelist,
            blacklist,
        )
        .await
        .with_context(|| {
            format!("Could not instantiate distributor for campaign with id {campaign_id}")
        })?;

        let updates = data_source
            .fetch_updates_in_range(
                distributor.distribution_period.from,
                distributor.distribution_period.to,
            )
            .await?;

        for update in updates.into_iter() {
            distributor.process(update)?;
        }

        distributor.finalize()
    }
}
