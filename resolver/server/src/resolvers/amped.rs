use std::{collections::HashMap, sync::Arc, time::Duration};

use alloy::primitives::Address;
use anyhow::Context;
use metrom_commons::{subgraphs::amped::AmpedSubgraphClient, utils::humanize_u256};
use metrom_resolver_commons::AmpedCollateral;
use moka::future::Cache;

use super::prices::PricesResolver;

const CACHE_KEY: Address = Address::ZERO;

pub struct AmpedResolver {
    chain_id: i32,
    cache: Cache<Address, HashMap<Address, AmpedCollateral>>,
    amped_subgraph_client: Arc<AmpedSubgraphClient>,
}

impl AmpedResolver {
    pub fn new(
        chain_id: i32,
        cache_ttl: Duration,
        amped_subgraph_client: Arc<AmpedSubgraphClient>,
    ) -> Self {
        Self {
            chain_id,
            cache: Cache::builder().time_to_live(cache_ttl).build(),
            amped_subgraph_client,
        }
    }

    pub async fn resolve_collaterals(
        &self,
        prices_resolver: &PricesResolver,
    ) -> anyhow::Result<(i32, HashMap<Address, AmpedCollateral>)> {
        let mut resolved = HashMap::new();

        if let Some(collaterals) = self.cache.get(&CACHE_KEY).await {
            for (address, collateral) in collaterals {
                resolved.insert(address, collateral);
            }

            return Ok((self.chain_id, resolved));
        }

        let collaterals = self
            .amped_subgraph_client
            .fetch_collaterals()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch collaterals from subgraph on chain with id {}",
                    self.chain_id
                )
            })?;

        let (_, resolved_prices) = prices_resolver
            .resolve(collaterals.keys().copied().collect())
            .await
            .context("Could not find resolved prices")?;

        let mut to_cache = HashMap::new();
        for (address, raw_collateral) in collaterals.into_iter() {
            let resolved_price = *resolved_prices
                .get(&address)
                .with_context(|| format!("No resolved price for address {address}"))?;

            let humanized_tvl = humanize_u256(raw_collateral.tvl, raw_collateral.decimals as u8)
                .with_context(|| {
                    format!("Could not humanize TVL for collateral with address {address}")
                })?;

            let collateral = AmpedCollateral {
                decimals: raw_collateral.decimals,
                symbol: raw_collateral.symbol,
                name: raw_collateral.name,
                tvl: raw_collateral.tvl,
                usd_tvl: humanized_tvl * resolved_price,
                usd_price: resolved_price,
            };

            resolved.insert(address, collateral.clone());
            to_cache.insert(address, collateral);
        }

        self.cache.insert(CACHE_KEY, to_cache.clone()).await;

        Ok((self.chain_id, resolved))
    }
}
