use alloy::{hex::ToHexExt, primitives::U256};
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        campaign_target::{CampaignTarget, HoldFungibleAssetTarget},
        positions::{BaseWeightedPosition, BaseWeightedPositions},
    },
};

use crate::{
    tasks::campaigns::process::{
        ProcessedWhitelistAndBlacklist, enforce_data_source_ready, process_whitelist_and_blacklist,
    },
    types::campaigns::{
        Campaign, CampaignProcessor, DistributablePosition, ProcessCampaignContext,
        ProcessedBundle, StoreableCampaignTarget,
    },
};

use super::distributor::Distributor;

impl DistributablePosition<HoldFungibleAssetTarget, 1> for BaseWeightedPosition {
    fn weights(
        &self,
        _: &Campaign,
        _: &HoldFungibleAssetTarget,
        _: [U256; 1],
    ) -> anyhow::Result<[U256; 1]> {
        Ok([self.virtual_weight()])
    }
}

impl StoreableCampaignTarget for HoldFungibleAssetTarget {
    fn wrap_for_update(self) -> Option<CampaignTarget> {
        None
    }
}

#[async_trait::async_trait]
impl CampaignProcessor<()> for HoldFungibleAssetTarget {
    async fn process(
        self,
        _: (),
        context: ProcessCampaignContext,
    ) -> anyhow::Result<ProcessedBundle> {
        let ProcessCampaignContext {
            chain_type,
            chain_id,
            distribution_period,
            data_sources_registry,
            mut campaign,
            ..
        } = context;

        let data_source = data_sources_registry
            .try_get_fungible_asset(chain_type, chain_id)
            .with_context(|| {
                format!(
                    "Could not get fungible assets data source for chain with type {chain_type} and id {chain_id}"
                )
            })?;

        enforce_data_source_ready(
            data_source,
            distribution_period.to,
            "Fungible asset",
            &self.asset.encode_hex_with_prefix(),
        )
        .await?;

        if distribution_period.needs_initialization {
            tracing::info!("Activating campaign with id {}", campaign.id);
            campaign.updated_at = Some(campaign.from);
        };

        let mut assets = vec![self.asset];
        assets.extend(self.staking_assets.iter().copied());

        let positions: BaseWeightedPositions =
            data_source.fetch_current_positions(assets).await?.into();

        let ProcessedWhitelistAndBlacklist {
            whitelist,
            blacklist,
        } = process_whitelist_and_blacklist(
            campaign.specification.as_ref(),
            None,
            Some(self.staking_assets.clone()),
        );

        Distributor::new(
            chain_type,
            campaign,
            self,
            distribution_period,
            // just one partition, i.e. no partitioning supported for this campaign type
            [U256_1_000_000],
            positions,
            None,
            whitelist,
            blacklist,
        )
        .await?
        .finalize()
    }
}
