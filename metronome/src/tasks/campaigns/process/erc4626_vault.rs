//! ERC-4626 vault campaign target.
//!
//! Vault rewards go to addresses holding the vault's share token at the
//! period-end block, pro-rata over their share count. Same shape as
//! `hold_fungible_asset` — vault shares are ERC-20s, so the existing
//! `FungibleAssetsDataSource` is the holder-snapshot oracle. The
//! `Erc4626VaultDataSource` only adds vault validation and metadata.
//!
//! Rewards attribute to whoever holds at the snapshot block, so a deposit
//! made just before the snapshot collects the period's reward. Acceptable
//! as long as the cron cadence is tight (recommended: ≤5 min). Same
//! limitation already applies to `hold_fungible_asset`.

use std::sync::Arc;

use alloy::{hex::ToHexExt, primitives::U256};
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        campaign_target::{CampaignTarget, Erc4626VaultTarget},
        chain_type::ChainType,
        positions::{BaseWeightedPosition, BaseWeightedPositions},
    },
};

use crate::{
    tasks::campaigns::process::{
        ProcessedWhitelistAndBlacklist, enforce_data_source_ready, process_whitelist_and_blacklist,
        retain_eoas_and_multisigs,
    },
    types::campaigns::{
        Campaign, CampaignProcessor, DistributablePosition, DistributionPeriod,
        ProcessCampaignContext, ProcessableCampaignTarget, ProcessedBundle,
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
        // KPI plumbing is left to whoever first ships a KPI campaign on a
        // vault — at that point the vault data source's `fetch_vault_usd_value`
        // gets composed with the existing pricing pipeline.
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

        let block_number = resolver_client
            .resolve_block_at(chain_type, chain_id, distribution_period.to)
            .await
            .with_context(|| {
                format!(
                    "Could not resolve block at {} for chain with type {chain_type} and id {chain_id}",
                    distribution_period.to
                )
            })?
            .number;

        let mut holders = fungible_assets_data_source
            .fetch_positions(self.vault, block_number)
            .await
            .with_context(|| {
                format!(
                    "Could not fetch share holders for ERC-4626 vault {} at block {block_number}",
                    self.vault
                )
            })?;

        retain_eoas_and_multisigs(&mut holders, resolver_client.as_ref(), chain_type, chain_id)
            .await?;

        let positions: BaseWeightedPositions = holders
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

        Distributor::new(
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
        .await?
        .finalize()
    }
}
