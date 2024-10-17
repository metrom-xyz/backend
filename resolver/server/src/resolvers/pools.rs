use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::Address;
use futures::{stream::FuturesUnordered, StreamExt};
use metrom_commons::clients::GetRetryableRpcHttpClientError;
use moka::future::Cache;
use serde::Serialize;
use thiserror::Error;

use crate::{
    db::{Db, ReadDbError},
    routes::pools::PoolWithTvl,
    subgraphs::amm::{AmmSubgraphClient, FetchAllFullPricedPoolsError, FetchPoolsByAddressError},
};

use super::{
    prices::{PricesResolver, ResolveBaseTokenUsdPricesError},
    tokens::{ResolveTokensError, TokensResolver},
};

pub struct PartiallyResolvedPool {
    pub amm: String,
    pub token0_address: Address,
    pub token1_address: Address,
    pub fee: Option<f64>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PoolToken {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Pool {
    pub amm: String,
    pub token0: PoolToken,
    pub token1: PoolToken,
    pub fee: Option<f64>,
}

#[derive(Error, Debug)]
pub enum ResolvePoolsError {
    #[error("Could not fetch pools from the database")]
    Db(#[source] ReadDbError),
    #[error("Could not fetch pools from subgraph on chain with id {0}")]
    Subgraph(i32, #[source] FetchPoolsByAddressError),
    #[error("Could not resolve pool tokens")]
    ResolveTokens(#[source] ResolveTokensError),
    #[error("Could not find resolved token 0 with address {0}")]
    MissingToken0(Address),
    #[error("Could not find resolved token 1 with address {0}")]
    MissingToken1(Address),
}

#[derive(Error, Debug)]
pub enum ResolveAllPoolsWithUsdTvlError {
    #[error("Unsupported AMM {0}")]
    UnsupportedAmm(String),
    #[error("Could not fetch pools from subgraph on chain with id {0}")]
    Subgraph(i32, #[source] FetchAllFullPricedPoolsError),
    #[error("Could not resolve base token USD prices")]
    ResolveBaseTokenUsdPrices(#[source] ResolveBaseTokenUsdPricesError),
}

const ALL_POOLS_WITH_TVL_CACHE_KEY: i32 = 1;

pub struct PoolsResolver {
    chain_id: i32,
    db: Arc<Db>,
    all_pools_with_tvl_cache: Cache<i32, HashMap<Address, PoolWithTvl>>,
    amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
}

impl PoolsResolver {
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
    ) -> Result<(i32, HashMap<Address, Pool>), ResolvePoolsError> {
        if addresses.is_empty() {
            return Ok((self.chain_id, HashMap::new()));
        }

        let mut resolved = self
            .db
            .read_pools(self.chain_id, &addresses)
            .await
            .map_err(ResolvePoolsError::Db)?;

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
            .map(|client| client.fetch_pools_by_addresses(unresolved_addresses.clone()))
            .collect();

        let mut partially_resolved_pools = HashMap::new();
        while let Some(result) = futures.next().await {
            partially_resolved_pools.extend(
                result
                    .map_err(|err| ResolvePoolsError::Subgraph(self.chain_id, err))?
                    .into_iter(),
            );
        }

        let (_, resolved_tokens) = tokens_resolver
            .resolve(
                partially_resolved_pools
                    .iter()
                    .fold(HashSet::new(), |mut acc, (_, pool)| {
                        acc.insert(pool.token0_address);
                        acc.insert(pool.token1_address);
                        acc
                    }),
            )
            .await
            .map_err(ResolvePoolsError::ResolveTokens)?;

        let mut to_cache = HashMap::new();
        for (address, pool) in partially_resolved_pools.into_iter() {
            let resolved_token0 = resolved_tokens
                .get(&pool.token0_address)
                .ok_or(ResolvePoolsError::MissingToken0(pool.token0_address))?
                .clone();
            let resolved_token1 = resolved_tokens
                .get(&pool.token1_address)
                .ok_or(ResolvePoolsError::MissingToken1(pool.token1_address))?
                .clone();

            let pool = Pool {
                amm: pool.amm,
                token0: PoolToken {
                    address: pool.token0_address,
                    decimals: resolved_token0.decimals,
                    symbol: resolved_token0.symbol,
                    name: resolved_token0.name,
                },
                token1: PoolToken {
                    address: pool.token1_address,
                    decimals: resolved_token1.decimals,
                    symbol: resolved_token1.symbol,
                    name: resolved_token1.name,
                },
                fee: pool.fee,
            };

            resolved.insert(address, pool.clone());
            to_cache.insert(address, pool);
        }

        if let Err(err) = self.db.write_pools(self.chain_id, to_cache).await {
            tracing::error!(
                "An error occurred while writing the resolved pools to the database: {:?}",
                err
            )
        }

        Ok((self.chain_id, resolved))
    }

    pub async fn resolve_all_with_usd_tvl(
        &self,
        amm: String,
        prices_resolver: &PricesResolver,
    ) -> Result<HashMap<Address, PoolWithTvl>, ResolveAllPoolsWithUsdTvlError> {
        if let Some(cached) = self
            .all_pools_with_tvl_cache
            .get(&ALL_POOLS_WITH_TVL_CACHE_KEY)
            .await
        {
            return Ok(cached.clone());
        }

        let base_token_usd_prices = prices_resolver
            .resolve_base_token_usd_prices()
            .await
            .map_err(|err| ResolveAllPoolsWithUsdTvlError::ResolveBaseTokenUsdPrices(err))?;

        let full_priced_pools = self
            .amm_subgraph_clients
            .iter()
            .find(|client| client.amm == amm.clone())
            .ok_or(ResolveAllPoolsWithUsdTvlError::UnsupportedAmm(amm.clone()))?
            .fetch_full_priced_pools_containing_tokens(
                base_token_usd_prices.keys().cloned().collect(),
            )
            .await
            .map_err(|err| ResolveAllPoolsWithUsdTvlError::Subgraph(self.chain_id, err))?;

        let mut resolved = HashMap::new();
        for full_priced_pool in full_priced_pools.iter() {
            let token0_usd_price = base_token_usd_prices.get(&full_priced_pool.token0.address);
            let token1_usd_price = base_token_usd_prices.get(&full_priced_pool.token1.address);

            let usd_tvl = match (token0_usd_price, token1_usd_price) {
                (None, None) => {
                    // a price could not be determined for both tokens in the pool, skip
                    continue;
                }
                (Some(token0_usd_price), Some(token1_usd_price)) => {
                    // both tokens in the pool are base tokens: sum the usd amounts
                    (full_priced_pool.token0.tvl * token0_usd_price)
                        + (full_priced_pool.token1.tvl * token1_usd_price)
                }
                (Some(token0_usd_price), None) => {
                    // in this case only the token 0 is a base token: calculate its usd
                    // value and duplicate it
                    (full_priced_pool.token0.tvl * token0_usd_price) * 2.0
                }
                (None, Some(token1_usd_price)) => {
                    // in this case only the token 1 is a base token: calculate its usd
                    // value and duplicate it
                    (full_priced_pool.token1.tvl * token1_usd_price) * 2.0
                }
            };

            resolved.insert(
                full_priced_pool.address,
                PoolWithTvl {
                    amm: amm.clone(),
                    fee: full_priced_pool.fee,
                    token0: PoolToken {
                        address: full_priced_pool.token0.address,
                        decimals: full_priced_pool.token0.decimals,
                        symbol: full_priced_pool.token0.symbol.clone(),
                        name: full_priced_pool.token0.name.clone(),
                    },
                    token1: PoolToken {
                        address: full_priced_pool.token1.address,
                        decimals: full_priced_pool.token1.decimals,
                        symbol: full_priced_pool.token1.symbol.clone(),
                        name: full_priced_pool.token1.name.clone(),
                    },
                    usd_tvl: Some(usd_tvl),
                },
            );
        }

        self.all_pools_with_tvl_cache
            .insert(ALL_POOLS_WITH_TVL_CACHE_KEY, resolved.clone())
            .await;

        Ok(resolved)
    }
}
