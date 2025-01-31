use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::Address;
use futures::{stream::FuturesUnordered, StreamExt};
use metrom_commons::clients::GetRetryableRpcHttpClientError;
use metrom_resolver_commons::AmmPool;
use moka::future::Cache;
use thiserror::Error;

use crate::{
    db::{Db, ReadDbError},
    resolvers::{
        prices::{PricesResolver, ResolveBaseTokenUsdPricesError},
        utils::resolve_priceable_pools_tvl,
    },
    subgraph::amms::{AmmSubgraphClient, PriceableAmmPool},
};

#[derive(Error, Debug)]
pub enum ResolveAmmPoolsError {
    #[error("Could not fetch pools from the database")]
    Db(#[source] ReadDbError),
    #[error("Could not fetch pools from subgraph on chain with id {0}")]
    Subgraph(i32, #[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("Could not resolve prices on chain with id {0}")]
    ResolveBaseTokenPrices(i32, #[source] ResolveBaseTokenUsdPricesError),
}

#[derive(Error, Debug)]
pub enum ResolveAllAmmPoolsWithUsdTvlError {
    #[error("Unsupported dex {0}")]
    UnsupportedDex(String),
    #[error("Could not fetch pools from subgraph on chain with id {0}")]
    Subgraph(i32, #[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("Could not resolve base token USD prices")]
    ResolveBaseTokenUsdPrices(#[source] ResolveBaseTokenUsdPricesError),
}

pub struct AmmResolver {
    chain_id: i32,
    db: Arc<Db>,
    all_pools_with_tvl_cache: Cache<String, HashMap<Address, AmmPool>>,
    tvl_cache: Cache<Address, f64>,
    amm_subgraph_clients: Arc<Vec<Box<dyn AmmSubgraphClient>>>,
    minimum_base_token_usd_liquidity: f64,
}

impl AmmResolver {
    pub fn new(
        chain_id: i32,
        db: Arc<Db>,
        amm_subgraph_clients: Arc<Vec<Box<dyn AmmSubgraphClient>>>,
        all_pools_with_tvl_cache_ttl: Duration,
        tvl_cache_ttl: Duration,
        minimum_base_token_usd_liquidity: f64,
    ) -> Result<Self, GetRetryableRpcHttpClientError> {
        Ok(Self {
            chain_id,
            db,
            all_pools_with_tvl_cache: Cache::builder()
                .time_to_live(all_pools_with_tvl_cache_ttl)
                .build(),
            tvl_cache: Cache::builder().time_to_live(tvl_cache_ttl).build(),
            amm_subgraph_clients,
            minimum_base_token_usd_liquidity,
        })
    }

    pub async fn resolve_pools(
        &self,
        addresses: HashSet<Address>,
        prices_resolver: &PricesResolver,
        with_tvl: bool,
    ) -> Result<(i32, HashMap<Address, AmmPool>), ResolveAmmPoolsError> {
        if addresses.is_empty() {
            return Ok((self.chain_id, HashMap::new()));
        }

        let mut resolved = self
            .db
            .read_amm_pools(self.chain_id, &addresses)
            .await
            .map_err(ResolveAmmPoolsError::Db)?;

        let mut unresolved_addresses = vec![];
        for address in addresses.into_iter() {
            if let Some(amm_pool) = resolved.get_mut(&address) {
                if !with_tvl {
                    continue;
                }

                if let Some(cached_tvl) = self.tvl_cache.get(&address).await {
                    amm_pool.usd_tvl = Some(cached_tvl);
                } else {
                    unresolved_addresses.push(address);
                }
            } else {
                unresolved_addresses.push(address);
            }
        }

        if unresolved_addresses.is_empty() {
            return Ok((self.chain_id, resolved));
        }

        let mut futures: FuturesUnordered<_> = self
            .amm_subgraph_clients
            .iter()
            .map(|client| client.fetch_priceable_pools_by_addresses(unresolved_addresses.clone()))
            .collect();

        let mut pools = HashMap::new();
        while let Some(result) = futures.next().await {
            pools.extend(
                result
                    .map_err(|err| ResolveAmmPoolsError::Subgraph(self.chain_id, err))?
                    .into_iter(),
            );
        }

        let mut resolved_usd_tvls = if with_tvl {
            let base_token_usd_prices = prices_resolver
                .resolve_base_token_usd_prices()
                .await
                .map_err(|err| ResolveAmmPoolsError::ResolveBaseTokenPrices(self.chain_id, err))?;

            Some(resolve_priceable_pools_tvl(
                &pools,
                None,
                &base_token_usd_prices,
            ))
        } else {
            None
        };

        let mut to_cache = HashMap::new();
        for (address, pool) in pools.into_iter() {
            let resolved_usd_tvl = if let Some(ref mut resolved_usd_tvls) = resolved_usd_tvls {
                resolved_usd_tvls.remove(&address)
            } else {
                None
            };

            if let Some(resolved_usd_tvl) = resolved_usd_tvl {
                self.tvl_cache.insert(address, resolved_usd_tvl).await;
            }

            let pool = match pool {
                PriceableAmmPool::Concentrated(pool) => AmmPool {
                    dex: pool.dex,
                    amm: pool.amm,
                    tokens: vec![pool.token0.into(), pool.token1.into()],
                    fee: pool.fee,
                    usd_tvl: resolved_usd_tvl,
                },
                PriceableAmmPool::StableSwap(pool) => {
                    let mut tokens = vec![pool.token0.into(), pool.token1.into()];

                    if let Some(token2) = pool.token2 {
                        tokens.push(token2.into());
                    }

                    AmmPool {
                        dex: pool.dex,
                        amm: pool.amm,
                        tokens,
                        fee: pool.fee,
                        usd_tvl: resolved_usd_tvl,
                    }
                }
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

    pub async fn resolve_all_pools_with_usd_tvl(
        &self,
        dex: String,
        prices_resolver: &PricesResolver,
    ) -> Result<HashMap<Address, AmmPool>, ResolveAllAmmPoolsWithUsdTvlError> {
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
            .filter(|client| {
                client.supports_get_all_pools_with_tvl() && client.dex() == dex.clone()
            })
            .map(|client| {
                client.fetch_priceable_pools_containing_tokens(base_token_addresses.clone())
            })
            .collect();

        if futures.is_empty() {
            return Err(ResolveAllAmmPoolsWithUsdTvlError::UnsupportedDex(
                dex.clone(),
            ));
        }

        let mut pools = HashMap::new();
        while let Some(result) = futures.next().await {
            pools.extend(
                result
                    .map_err(|err| ResolveAllAmmPoolsWithUsdTvlError::Subgraph(self.chain_id, err))?
                    .into_iter(),
            );
        }

        let usd_tvls = resolve_priceable_pools_tvl(
            &pools,
            Some(self.minimum_base_token_usd_liquidity),
            &base_token_usd_prices,
        );

        let mut resolved = HashMap::new();
        for (_, pool) in pools.into_iter() {
            match pool {
                PriceableAmmPool::Concentrated(pool) => {
                    if let Some(usd_tvl) = usd_tvls.get(&pool.address).copied() {
                        resolved.insert(
                            pool.address,
                            AmmPool {
                                dex: pool.dex,
                                amm: pool.amm,
                                tokens: vec![pool.token0.into(), pool.token1.into()],
                                fee: pool.fee,
                                usd_tvl: Some(usd_tvl),
                            },
                        );
                    }
                }
                PriceableAmmPool::StableSwap(pool) => {
                    if let Some(usd_tvl) = usd_tvls.get(&pool.address).copied() {
                        let mut tokens = vec![pool.token0.into(), pool.token1.into()];

                        if let Some(token2) = pool.token2 {
                            tokens.push(token2.into());
                        }

                        resolved.insert(
                            pool.address,
                            AmmPool {
                                dex: pool.dex,
                                amm: pool.amm,
                                tokens,
                                fee: pool.fee,
                                usd_tvl: Some(usd_tvl),
                            },
                        );
                    }
                }
            }
        }

        self.all_pools_with_tvl_cache
            .insert(dex.clone(), resolved.clone())
            .await;

        Ok(resolved)
    }
}
