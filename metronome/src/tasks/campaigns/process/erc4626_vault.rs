//! ERC-4626 vault campaign target.
//!
//! Vault rewards go to addresses holding the vault's share token at the
//! period-end block, pro-rata over their share count. Same shape as
//! `hold_fungible_asset` — vault shares are ERC-20s, so the existing
//! `FungibleAssetsDataSource` is the holder-snapshot oracle. The
//! `Erc4626VaultDataSource` only adds vault validation and metadata.

use std::{collections::HashSet, sync::Arc};

use alloy::{hex::ToHexExt, primitives::U256};
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        address::Address,
        campaign_target::{CampaignTarget, Erc4626VaultTarget},
        chain_type::ChainType,
        positions::{BaseWeightedPosition, BaseWeightedPositions},
    },
};
use metrom_data_sources::traits::fungible_assets::FungibleAssetUpdateEvent;

use crate::{
    tasks::campaigns::process::{
        ProcessedWhitelistAndBlacklist, classify_eoas_and_multisigs, enforce_data_source_ready,
        fungible_asset_updates_processor::FungibleAssetUpdatesProcessor,
        process_whitelist_and_blacklist,
    },
    types::campaigns::{
        Campaign, CampaignProcessor, DistributablePosition, DistributionPeriod,
        ProcessCampaignContext, ProcessableCampaignTarget, ProcessedBundle, UpdatesProcessor,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

use super::distributor::Distributor;

impl DistributablePosition<Erc4626VaultTarget, 1> for BaseWeightedPosition {
    fn weights(
        &self,
        _: &Campaign,
        _: &Erc4626VaultTarget,
        _: [U256; 1],
    ) -> anyhow::Result<[U256; 1]> {
        Ok([self.virtual_weight()])
    }
}

#[async_trait::async_trait]
impl ProcessableCampaignTarget for Erc4626VaultTarget {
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
        Ok(None)
    }
}

#[async_trait::async_trait]
impl CampaignProcessor for Erc4626VaultTarget {
    async fn process(self, context: ProcessCampaignContext) -> anyhow::Result<ProcessedBundle> {
        let ProcessCampaignContext {
            chain_type,
            chain_id,
            db,
            distribution_period,
            data_sources_registry,
            mut campaign,
            resolver_client,
            fixed_apr_data,
            ..
        } = context;

        let vault_data_source = data_sources_registry
            .try_get_erc4626_vault(chain_type, chain_id, &self.brand)
            .with_context(|| {
                format!(
                    "Could not get ERC-4626 vault data source for brand {} on chain with type {chain_type} and id {chain_id}",
                    self.brand
                )
            })?;
        let fungible_assets_data_source = data_sources_registry
            .try_get_fungible_asset(chain_type, chain_id)
            .with_context(|| {
                format!(
                    "Could not get fungible assets data source for chain with type {chain_type} and id {chain_id}"
                )
            })?;

        enforce_data_source_ready(
            vault_data_source,
            distribution_period.to,
            "ERC-4626 vault",
            &self.brand,
        )
        .await?;
        enforce_data_source_ready(
            fungible_assets_data_source,
            distribution_period.to,
            "Fungible asset",
            &self.vault.encode_hex_with_prefix(),
        )
        .await?;

        if distribution_period.needs_initialization {
            tracing::info!("Activating campaign with id {}", campaign.id);
            campaign.updated_at = Some(campaign.from);
        };

        let event_driven = fungible_assets_data_source.supports_fungible_asset_updates();

        let (mut initial_holders, period_transfers) = if event_driven {
            let from_block = resolver_client
                .resolve_block_at(chain_type, chain_id, distribution_period.from)
                .await
                .with_context(|| {
                    format!("Could not resolve block at {}", distribution_period.from)
                })?
                .number;
            let to_block = resolver_client
                .resolve_block_at(chain_type, chain_id, distribution_period.to)
                .await
                .with_context(|| format!("Could not resolve block at {}", distribution_period.to))?
                .number;
            let initial = fungible_assets_data_source
                .fetch_positions(self.vault, from_block)
                .await?;
            let transfers = fungible_assets_data_source
                .fetch_transfers(self.vault, from_block + 1, to_block)
                .await?;
            (initial, Some(transfers))
        } else {
            let block_number = resolver_client
                .resolve_block_at(chain_type, chain_id, distribution_period.to)
                .await
                .with_context(|| format!("Could not resolve block at {}", distribution_period.to))?
                .number;
            (
                fungible_assets_data_source
                    .fetch_positions(self.vault, block_number)
                    .await
                    .with_context(|| {
                        format!(
                            "Could not fetch share holders for ERC-4626 vault {} at block {block_number}",
                            self.vault
                        )
                    })?,
                None,
            )
        };

        let mut union: HashSet<Address> = initial_holders.keys().copied().collect();
        if let Some(transfers) = period_transfers.as_ref() {
            for update in transfers {
                let FungibleAssetUpdateEvent::Transfer { from, to, .. } = &update.event;
                union.insert(*from);
                union.insert(*to);
            }
        }
        let tracked =
            classify_eoas_and_multisigs(union, resolver_client.as_ref(), chain_type, chain_id)
                .await?;
        initial_holders.retain(|address, _| tracked.contains(address));

        let positions: BaseWeightedPositions = initial_holders
            .into_iter()
            .map(|(account, balance)| {
                BaseWeightedPosition::new_non_negative(account.into(), account, balance, None)
            })
            .collect::<Vec<BaseWeightedPosition>>()
            .into();

        let ProcessedWhitelistAndBlacklist {
            whitelist,
            blacklist,
        } = process_whitelist_and_blacklist(campaign.specification.as_ref(), None, None);

        let distributor = Distributor::new(
            chain_type,
            chain_id,
            db.clone(),
            campaign,
            self,
            distribution_period,
            [U256_1_000_000],
            positions,
            fixed_apr_data,
            whitelist,
            blacklist,
        )
        .await?;

        let mut processor = FungibleAssetUpdatesProcessor::new(distributor, tracked);

        if let Some(transfers) = period_transfers {
            for update in transfers {
                processor.process(update)?;
            }
        }

        processor.finalize()
    }
}
