use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::Address;
use futures::{stream::FuturesUnordered, StreamExt};
use metrom_commons::clients::GetRetryableRpcHttpClientError;
use metrom_resolver_commons::{AmmPool, AmmPoolWithTvl, TokenWithAddress};
use moka::future::Cache;
use thiserror::Error;

use crate::{
    db::{Db, ReadDbError},
    resolvers::{
        prices::{PricesResolver, ResolveBaseTokenUsdPricesError},
        tokens::{ResolveTokensError, TokensResolver},
    },
    subgraph::amm::{AmmSubgraphClient, AmmSubgraphClientError},
};

#[derive(Error, Debug)]
pub enum ResolveAmmPoolsError {
    #[error("Could not fetch pools from the database")]
    Db(#[source] ReadDbError),
    #[error("Could not fetch pools from subgraph on chain with id {0}")]
    Subgraph(i32, #[source] AmmSubgraphClientError),
    #[error("Could not resolve pool tokens")]
    ResolveTokens(#[source] ResolveTokensError),
    #[error("Could not find resolved pool token with address {0}")]
    MissingToken(Address),
}

#[derive(Error, Debug)]
pub enum ResolveAllAmmPoolsWithUsdTvlError {
    #[error("Unsupported dex {0}")]
    UnsupportedDex(String),
    #[error("Could not fetch pools from subgraph on chain with id {0}")]
    Subgraph(i32, #[source] AmmSubgraphClientError),
    #[error("Could not resolve base token USD prices")]
    ResolveBaseTokenUsdPrices(#[source] ResolveBaseTokenUsdPricesError),
}

pub struct AmmPoolsResolver {
    chain_id: i32,
    db: Arc<Db>,
    all_pools_with_tvl_cache: Cache<String, HashMap<Address, AmmPoolWithTvl>>,
    amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
}

impl AmmPoolsResolver {
    pub fn new(
        chain_id: i32,
        db: Arc<Db>,
        amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
        all_pools_with_tvl_cache_ttl: Duration,
    ) -> Result<Self, GetRetryableRpcHttpClientError> {
        Ok(Self {
            chain_id,
            db,
            all_pools_with_tvl_cache: Cache::builder()
                .time_to_live(all_pools_with_tvl_cache_ttl)
                .build(),
            amm_subgraph_clients,
        })
    }

    pub async fn resolve(
        &self,
        addresses: HashSet<Address>,
        tokens_resolver: &TokensResolver,
    ) -> Result<(i32, HashMap<Address, AmmPool>), ResolveAmmPoolsError> {
        if addresses.is_empty() {
            return Ok((self.chain_id, HashMap::new()));
        }

        let mut resolved = self
            .db
            .read_amm_pools(self.chain_id, &addresses)
            .await
            .map_err(ResolveAmmPoolsError::Db)?;

        let unresolved_addresses: Vec<Address> = addresses
            .into_iter()
            .filter(|address| !resolved.contains_key(address))
            .collect();

        if unresolved_addresses.is_empty() {
            return Ok((self.chain_id, resolved));
        }

        let mut futures: FuturesUnordered<_> = self
            .amm_subgraph_clients
            .iter()
            .map(|client| {
                client.fetch_partially_resolved_pools_by_addresses(unresolved_addresses.clone())
            })
            .collect();

        let mut partially_resolved_pools = HashMap::new();
        while let Some(result) = futures.next().await {
            partially_resolved_pools.extend(
                result
                    .map_err(|err| ResolveAmmPoolsError::Subgraph(self.chain_id, err))?
                    .into_iter(),
            );
        }

        let (_, resolved_tokens) = tokens_resolver
            .resolve(
                partially_resolved_pools
                    .iter()
                    .fold(HashSet::new(), |mut acc, (_, pool)| {
                        acc.extend(pool.token_addresses.iter());
                        acc
                    }),
            )
            .await
            .map_err(ResolveAmmPoolsError::ResolveTokens)?;

        let mut to_cache = HashMap::new();
        for (address, pool) in partially_resolved_pools.into_iter() {
            let mut tokens = vec![];
            for address in pool.token_addresses {
                let resolved_token = resolved_tokens
                    .get(&address)
                    .ok_or(ResolveAmmPoolsError::MissingToken(address))?
                    .clone();
                tokens.push(TokenWithAddress {
                    address,
                    decimals: resolved_token.decimals,
                    symbol: resolved_token.symbol,
                    name: resolved_token.name,
                });
            }

            let pool = AmmPool {
                dex: pool.dex,
                amm: pool.amm,
                tokens,
                fee: pool.fee,
            };

            resolved.insert(address, pool.clone());
            to_cache.insert(address, pool);
        }

        if let Err(err) = self.db.write_amm_pools(self.chain_id, to_cache).await {
            tracing::error!(
                "An error occurred while writing the resolved AMM pools to the database: {:?}",
                err
            )
        }

        Ok((self.chain_id, resolved))
    }

    pub async fn resolve_all_with_usd_tvl(
        &self,
        dex: String,
        prices_resolver: &PricesResolver,
    ) -> Result<HashMap<Address, AmmPoolWithTvl>, ResolveAllAmmPoolsWithUsdTvlError> {
        if let Some(cached) = self.all_pools_with_tvl_cache.get(&dex).await {
            return Ok(cached.clone());
        }

        let base_token_usd_prices = prices_resolver
            .resolve_base_token_usd_prices()
            .await
            .map_err(ResolveAllAmmPoolsWithUsdTvlError::ResolveBaseTokenUsdPrices)?;

        let base_token_addresses: Vec<Address> = base_token_usd_prices.keys().copied().collect();
        let mut futures: FuturesUnordered<_> = self
            .amm_subgraph_clients
            .iter()
            .filter(|client| client.supports_get_all_pools_with_tvl && client.dex == dex.clone())
            .map(|client| {
                client.fetch_full_priced_pools_containing_tokens(base_token_addresses.clone())
            })
            .collect();

        if futures.is_empty() {
            return Err(ResolveAllAmmPoolsWithUsdTvlError::UnsupportedDex(
                dex.clone(),
            ));
        }

        let mut full_priced_pools = vec![];
        while let Some(result) = futures.next().await {
            full_priced_pools.extend(
                result
                    .map_err(|err| ResolveAllAmmPoolsWithUsdTvlError::Subgraph(self.chain_id, err))?
                    .into_iter(),
            );
        }

        let mut resolved = HashMap::new();
        for full_priced_pool in full_priced_pools.into_iter() {
            let token_usd_tvls: Vec<Option<f64>> = full_priced_pool
                .tokens
                .iter()
                .map(|token| {
                    base_token_usd_prices
                        .get(&token.address)
                        .map(|usd_price| usd_price * token.tvl)
                })
                .collect();

            // here we calculate the average USD TVL of one token in the pool and multiply it by the amount of tokens in the pool
            // if no valid TVL measurement was found (i.e. no base token is in the pool, we just skip)
            let valid_usd_tvl_measurements_count = token_usd_tvls.iter().filter_map(|&x| x).count();
            if valid_usd_tvl_measurements_count == 0 {
                continue;
            }

            let total_usd_tvl: f64 = token_usd_tvls.iter().filter_map(|&x| x).sum();
            let average_token_usd_tvl = total_usd_tvl / valid_usd_tvl_measurements_count as f64;

            let usd_tvl = token_usd_tvls
                .into_iter()
                .fold(0.0, |total_usd_tvl, token_usd_tvl| {
                    if let Some(token_usd_tvl) = token_usd_tvl {
                        total_usd_tvl + token_usd_tvl
                    } else {
                        total_usd_tvl + average_token_usd_tvl
                    }
                });

            resolved.insert(
                full_priced_pool.address,
                AmmPoolWithTvl {
                    dex: full_priced_pool.dex,
                    amm: full_priced_pool.amm,
                    fee: full_priced_pool.fee,
                    tokens: full_priced_pool
                        .tokens
                        .into_iter()
                        .map(|token| TokenWithAddress {
                            address: token.address,
                            decimals: token.decimals,
                            name: token.name,
                            symbol: token.symbol,
                        })
                        .collect(),
                    usd_tvl: Some(usd_tvl),
                },
            );
        }

        self.all_pools_with_tvl_cache
            .insert(dex.clone(), resolved.clone())
            .await;

        Ok(resolved)
    }
}
