use std::{collections::HashSet, sync::Arc};

use alloy::{hex::ToHexExt, primitives::U256};
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        address::Address,
        campaign_target::{CampaignTarget, HoldFungibleAssetTarget},
        chain_type::ChainType,
        positions::{BaseWeightedPosition, BaseWeightedPositions},
    },
};

use crate::{
    tasks::campaigns::process::{
        ProcessedWhitelistAndBlacklist, enforce_data_source_ready, process_whitelist_and_blacklist,
    },
    types::campaigns::{
        Campaign, CampaignProcessor, DistributablePosition, DistributionPeriod,
        ProcessCampaignContext, ProcessableCampaignTarget, ProcessedBundle,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

use super::distributor::Distributor;

const ACCOUNTS_CHUNK_SIZE: usize = 200;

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

#[async_trait::async_trait]
impl ProcessableCampaignTarget for HoldFungibleAssetTarget {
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
        // KPI measurements are not supported
        Ok(None)
    }
}

#[async_trait::async_trait]
impl CampaignProcessor for HoldFungibleAssetTarget {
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

        let mut holders = data_source.fetch_current_positions(self.asset).await?;

        let mut contracts = vec![];
        for (account, position) in &holders {
            if position.is_contract {
                contracts.push(*account);
            }
        }

        let chunks: Vec<HashSet<Address>> = contracts
            .chunks(ACCOUNTS_CHUNK_SIZE)
            .map(|contracts| contracts.iter().cloned().collect())
            .collect();
        for chunk in chunks {
            let resolved = resolver_client
                .resolve_multisigs_in_chain(chain_type, chain_id, chunk)
                .await
                .context("Could not resolve chunked multisigs status")?;

            // if the contract is not a multisig, we remove it from the holders list
            for (contract, multisig) in resolved {
                if !multisig {
                    holders.remove(&contract);
                }
            }
        }

        let positions: BaseWeightedPositions = holders
            .into_iter()
            .map(|(account, position)| {
                BaseWeightedPosition::new_non_negative(
                    account.into(),
                    account,
                    position.balance,
                    None,
                )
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
            // just one partition, i.e. no partitioning supported for this campaign type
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
