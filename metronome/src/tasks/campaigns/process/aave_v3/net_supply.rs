use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    get_nested, nested_entry_or_default, remove_nested,
    types::{
        ByChainTypeAndId,
        address::Address,
        campaign_target::{AaveV3NetSupplyTarget, CampaignTarget},
        chain_type::ChainType,
        positions::{BaseWeightedPosition, BaseWeightedPositions},
    },
    utils::dehumanize_i256,
};

use crate::{
    tasks::campaigns::process::{
        ProcessedWhitelistAndBlacklist, distributor::Distributor, enforce_data_source_ready,
        process_whitelist_and_blacklist,
    },
    types::campaigns::{
        Campaign, CampaignProcessor, DistributablePosition, DistributionPeriod,
        ProcessCampaignContext, ProcessableCampaignTarget, ProcessedBundle,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

impl DistributablePosition<AaveV3NetSupplyTarget, 1> for BaseWeightedPosition {
    fn weights(
        &self,
        _: &Campaign,
        _: &AaveV3NetSupplyTarget,
        _: [U256; 1],
    ) -> anyhow::Result<[U256; 1]> {
        Ok([self.virtual_weight()])
    }
}

#[async_trait::async_trait]
impl ProcessableCampaignTarget for AaveV3NetSupplyTarget {
    fn wrap_for_update(self) -> Option<CampaignTarget> {
        None
    }

    async fn kpi_measurement(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        db: Arc<Db>,
        distribution_period: &DistributionPeriod,
    ) -> anyhow::Result<Option<f64>> {
        Ok(db
            .get_average_aave_v3_usd_net_supply_measurement_in_range(
                chain_type,
                chain_id,
                self.brand.clone(),
                self.market,
                self.collateral,
                self.blacklisted_cross_borrow_collaterals.clone(),
                distribution_period.from,
                distribution_period.to,
            )
            .await?)
    }
}

#[async_trait::async_trait]
impl CampaignProcessor for AaveV3NetSupplyTarget {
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
            .try_get_aave_v3(chain_type, chain_id, &self.brand)
            .with_context(|| {
                format!(
                    "Could not get Aave v3 data source for brand {} in chain with type {} and id {}",
                    &self.brand, chain_type, chain_id
                )
            })?;

        enforce_data_source_ready(data_source, distribution_period.to, "Aave v3", &self.brand)
            .await?;

        let mut collateral_addresses: ByChainTypeAndId<HashSet<Address>> = HashMap::new();
        let entry = nested_entry_or_default!(collateral_addresses, chain_type, chain_id);
        entry.insert(self.collateral);
        entry.extend(self.blacklisted_cross_borrow_collaterals.clone());
        let mut resolved_collateral_prices = resolver_client
            .resolve_priced_tokens(collateral_addresses)
            .await
            .context("Could not resolve collateral USD prices")?;
        let resolved_collateral_prices = remove_nested!(
            resolved_collateral_prices,
            chain_type,
            chain_id
        )
        .with_context(|| {
            format!(
                "No resolved USD prices found for chain with type {chain_type} and id {chain_id}"
            )
        })?;

        let collateral_usd_price = get_nested!(resolved_collateral_prices, self.collateral)
            .with_context(|| {
                format!(
                    "No resolved USD price found for collateral {} in chain with type {} and id {}",
                    self.collateral, chain_type, chain_id
                )
            })?
            .usd_price;

        if distribution_period.needs_initialization {
            campaign.updated_at = Some(campaign.from);
        }

        let to_block = resolver_client
            .resolve_block_at(chain_type, chain_id, distribution_period.to)
            .await?;

        let net_positions = data_source
            .fetch_net_positions_at_block(
                to_block.number,
                self.market,
                self.collateral,
                self.blacklisted_cross_borrow_collaterals
                    .clone()
                    .into_iter()
                    .collect(),
            )
            .await?;

        let mut positions: Vec<BaseWeightedPosition> = vec![];
        for (account, net_position) in net_positions {
            let mut usd_net_supply = net_position.supply * collateral_usd_price;
            for (token, debt) in net_position.debts {
                let usd_price = get_nested!(resolved_collateral_prices, token)
                    .with_context(||
                        format!("No resolved USD price found for blacklisted cross borrow collateral with address {token} in chain with type {chain_type} and id {chain_id}")
                    )?
                    .usd_price;
                usd_net_supply -= debt * usd_price;
            }
            positions.push(BaseWeightedPosition::new_maybe_negative(
                account.into(),
                account,
                dehumanize_i256(usd_net_supply, 18)
                    .context("Could not dehumanize USD net supply")?,
                None,
            ));
        }
        let positions: BaseWeightedPositions = positions.into();

        let ProcessedWhitelistAndBlacklist {
            whitelist,
            blacklist,
        } = process_whitelist_and_blacklist(
            campaign.specification.as_ref(),
            additional_whitelist.clone(),
            additional_blacklist.clone(),
        );

        Distributor::new(
            chain_type,
            chain_id,
            db,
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
