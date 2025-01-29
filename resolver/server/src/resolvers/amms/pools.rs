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
        utils::resolve_priceable_pools_tvl,
    },
    subgraph::amms::{
        AmmSubgraphClient, ConcentratedPriceableAmmPool, FullPriceableAmmPool, PriceableAmmPool,
        StableSwapPriceableAmmPool, TokenWithTvl,
    },
};

#[derive(Error, Debug)]
pub enum ResolveAmmPoolsError {
    #[error("Could not fetch pools from the database")]
    Db(#[source] ReadDbError),
    #[error("Could not fetch pools from subgraph on chain with id {0}")]
    Subgraph(i32, #[source] Box<dyn std::error::Error + Send + Sync>),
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
    Subgraph(i32, #[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("Could not resolve base token USD prices")]
    ResolveBaseTokenUsdPrices(#[source] ResolveBaseTokenUsdPricesError),
}

pub struct AmmPoolsResolver {
    chain_id: i32,
    db: Arc<Db>,
    all_pools_with_tvl_cache: Cache<String, HashMap<Address, AmmPoolWithTvl>>,
    amm_subgraph_clients: Arc<Vec<Box<dyn AmmSubgraphClient>>>,
    minimum_base_token_usd_liquidity: f64,
}

impl AmmPoolsResolver {
    pub fn new(
        chain_id: i32,
        db: Arc<Db>,
        amm_subgraph_clients: Arc<Vec<Box<dyn AmmSubgraphClient>>>,
        all_pools_with_tvl_cache_ttl: Duration,
        minimum_base_token_usd_liquidity: f64,
    ) -> Result<Self, GetRetryableRpcHttpClientError> {
        Ok(Self {
            chain_id,
            db,
            all_pools_with_tvl_cache: Cache::builder()
                .time_to_live(all_pools_with_tvl_cache_ttl)
                .build(),
            amm_subgraph_clients,
            minimum_base_token_usd_liquidity,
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

        let mut full_priceable_pools = vec![];
        while let Some(result) = futures.next().await {
            full_priceable_pools.extend(
                result
                    .map_err(|err| ResolveAllAmmPoolsWithUsdTvlError::Subgraph(self.chain_id, err))?
                    .into_iter(),
            );
        }

        let usd_tvls = resolve_priceable_pools_tvl(
            full_priceable_pools
                .iter()
                .map(|pool| match pool {
                    FullPriceableAmmPool::Concentrated(ref priceable_pool) => {
                        PriceableAmmPool::Concentrated(ConcentratedPriceableAmmPool {
                            address: priceable_pool.address,
                            token0: TokenWithTvl {
                                address: priceable_pool.token0.address,
                                tvl: priceable_pool.token0.tvl,
                            },
                            token1: TokenWithTvl {
                                address: priceable_pool.token1.address,
                                tvl: priceable_pool.token1.tvl,
                            },
                            price: priceable_pool.price,
                        })
                    }
                    FullPriceableAmmPool::StableSwap(ref priceable_pool) => {
                        PriceableAmmPool::StableSwap(StableSwapPriceableAmmPool {
                            address: priceable_pool.address,
                            token0: TokenWithTvl {
                                address: priceable_pool.token0.address,
                                tvl: priceable_pool.token0.tvl,
                            },
                            token1: TokenWithTvl {
                                address: priceable_pool.token1.address,
                                tvl: priceable_pool.token1.tvl,
                            },
                            token2: priceable_pool.token2.as_ref().map(|token2| TokenWithTvl {
                                address: token2.address,
                                tvl: token2.tvl,
                            }),
                        })
                    }
                })
                .collect(),
            Some(self.minimum_base_token_usd_liquidity),
            &base_token_usd_prices,
        );

        let mut resolved = HashMap::new();
        for priceable_pool in full_priceable_pools.into_iter() {
            match priceable_pool {
                FullPriceableAmmPool::Concentrated(priceable_pool) => {
                    if let Some(usd_tvl) = usd_tvls.get(&priceable_pool.address).copied() {
                        resolved.insert(
                            priceable_pool.address,
                            AmmPoolWithTvl {
                                dex: priceable_pool.dex,
                                amm: priceable_pool.amm,
                                tokens: vec![
                                    TokenWithAddress {
                                        address: priceable_pool.token0.address,
                                        decimals: priceable_pool.token0.decimals,
                                        symbol: priceable_pool.token0.symbol,
                                        name: priceable_pool.token0.name,
                                    },
                                    TokenWithAddress {
                                        address: priceable_pool.token1.address,
                                        decimals: priceable_pool.token1.decimals,
                                        symbol: priceable_pool.token1.symbol,
                                        name: priceable_pool.token1.name,
                                    },
                                ],
                                fee: priceable_pool.fee,
                                usd_tvl: Some(usd_tvl),
                            },
                        );
                    }
                }
                FullPriceableAmmPool::StableSwap(priceable_pool) => {
                    if let Some(usd_tvl) = usd_tvls.get(&priceable_pool.address).copied() {
                        let mut tokens = vec![
                            TokenWithAddress {
                                address: priceable_pool.token0.address,
                                decimals: priceable_pool.token0.decimals,
                                symbol: priceable_pool.token0.symbol,
                                name: priceable_pool.token0.name,
                            },
                            TokenWithAddress {
                                address: priceable_pool.token1.address,
                                decimals: priceable_pool.token1.decimals,
                                symbol: priceable_pool.token1.symbol,
                                name: priceable_pool.token1.name,
                            },
                        ];

                        if let Some(token2) = priceable_pool.token2 {
                            tokens.push(TokenWithAddress {
                                address: token2.address,
                                decimals: token2.decimals,
                                symbol: token2.symbol,
                                name: token2.name,
                            });
                        }

                        resolved.insert(
                            priceable_pool.address,
                            AmmPoolWithTvl {
                                dex: priceable_pool.dex,
                                amm: priceable_pool.amm,
                                tokens,
                                fee: priceable_pool.fee,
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
