#![deny(elided_lifetimes_in_paths)]

mod db;
mod errors;
mod resolvers;
mod routes;
mod subgraphs;
mod types;
mod utils;

use std::{collections::HashMap, sync::Arc, time::Duration};

use db::WriteDbError;
use futures::stream::{FuturesUnordered, StreamExt};
use metrom_commons::clients::defillama::DefiLlamaClient;
use resolvers::{
    pools::{Pool, PoolToken},
    tokens::Token,
};
use routes::pools::GetAllWithUsdTvlsQuery;
use subgraphs::amm::FetchAllPoolsError;
use thiserror::Error;
use warp::Filter;

use crate::{
    db::Db,
    errors::handle_rejection,
    resolvers::{
        pools::PoolsResolver, prices::PricesResolver, tokens::TokensResolver, tvls::TvlsResolver,
    },
    subgraphs::amm::AmmSubgraphClient,
    types::ChainCallContext,
    types::{Config, Resolvers},
};

const MAX_BODY_SIZE_BYTES: u64 = 1024 * 32;

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Arc::new(
        Db::connect(config.db.connection_string, config.db.ca_certificate_path)
            .await
            .expect("Could not connect to the database"),
    );

    let prices_cache_ttl = Duration::from_secs(config.pricing.cache_duration_seconds);

    let defillama_client =
        Arc::new(DefiLlamaClient::new().expect("Could not instantiate DefiLlama client"));

    let mut call_context = HashMap::new();
    for (chain_id, chain_config) in config.chains.into_iter() {
        let mut amm_subgraph_clients = vec![];
        for (amm, amm_config) in chain_config.amms.into_iter() {
            amm_subgraph_clients.push(
                AmmSubgraphClient::new(amm.clone(), amm_config.fee_unit, amm_config.subgraph_url)
                    .unwrap_or_else(|err| {
                        panic!(
                            "Could not get AMM subgraph client for {} on chain with id {}: {:?}",
                            amm, chain_id, err
                        )
                    }),
            );
        }
        let amm_subgraph_clients = Arc::new(amm_subgraph_clients);

        let (precached_tokens, precached_pools) =
            precache_tokens_and_pools(chain_id, amm_subgraph_clients.clone(), db.clone())
                .await
                .unwrap_or_else(|err| {
                    panic!(
                        "Could not precache tokens and pools on chain with id {}: {:?}",
                        chain_id, err
                    )
                });
        tracing::info!("Precached {precached_tokens} tokens and {precached_pools} pools in chain with id {chain_id}");

        let token_resolver = TokensResolver::new(
            chain_id,
            db.clone(),
            chain_config.rpc_url,
            chain_config.multicall3_address,
        )
        .unwrap_or_else(|err| {
            panic!(
                "Could not initialize tokens resolver for chain with id {}: {:?}",
                chain_id, err
            )
        });

        let pools_resolver = PoolsResolver::new(chain_id, db.clone(), amm_subgraph_clients.clone())
            .unwrap_or_else(|err| {
                panic!(
                    "Could not initialize pools resolver for chain with id {}: {:?}",
                    chain_id, err
                )
            });

        let prices_resolver = PricesResolver::new(
            chain_id,
            prices_cache_ttl,
            chain_config.base_tokens.clone(),
            defillama_client.clone(),
            amm_subgraph_clients.clone(),
            config.pricing.minimum_base_token_usd_liquidity,
        )
        .unwrap_or_else(|err| {
            panic!(
                "Could not initialize prices resolver for chain with id {}: {:?}",
                chain_id, err
            )
        });

        let tvls_resolver = TvlsResolver::new(
            chain_id,
            prices_cache_ttl,
            chain_config.base_tokens,
            amm_subgraph_clients.clone(),
        )
        .unwrap_or_else(|err| {
            panic!(
                "Could not initialize TVLs resolver for chain with id {}: {:?}",
                chain_id, err
            )
        });

        call_context.insert(
            chain_id,
            ChainCallContext {
                amm_subgraph_clients: amm_subgraph_clients.clone(),
                resolvers: Resolvers {
                    tokens: token_resolver,
                    pools: pools_resolver,
                    prices: prices_resolver,
                    tvls: tvls_resolver,
                },
            },
        );
    }
    let call_context = Arc::new(call_context);

    let global_filter = warp::any().map(move || call_context.clone());

    let v1_resolvers_filter = global_filter
        .and(warp::path("v1"))
        .and(warp::path("resolvers"));

    let tokens_resolver = v1_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("tokens"))
        .and(warp::query::<routes::tokens::Query>())
        .and(warp::body::json())
        .and_then(routes::tokens::resolve);

    let pools_resolver = v1_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("pools"))
        .and(warp::query::<routes::pools::ResolveQuery>())
        .and(warp::body::json())
        .and_then(routes::pools::resolve);

    let prices_resolver = v1_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("prices"))
        .and(warp::body::json())
        .and_then(routes::prices::resolve);

    let tvls_resolver = v1_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("tvls"))
        .and(warp::body::json())
        .and_then(routes::tvls::resolve);

    let pools_with_usd_tvls_resolver = v1_resolvers_filter
        .clone()
        .and(warp::get())
        .and(warp::path!("pools-with-usd-tvls"))
        .and(warp::query::query::<GetAllWithUsdTvlsQuery>())
        .and_then(routes::pools::get_all_with_usd_tvls);

    warp::serve(
        tokens_resolver
            .or(pools_resolver)
            .or(prices_resolver)
            .or(tvls_resolver)
            .or(pools_with_usd_tvls_resolver)
            .recover(handle_rejection)
            .with(warp::trace::request()),
    )
    .run((config.api.host, config.api.port))
    .await;
}

#[derive(Error, Debug)]
pub enum PrecacheTokensAndPoolsError {
    #[error("Could not fetch all pools from subgraph on chain with id {0}")]
    Subgraph(i32, #[source] FetchAllPoolsError),
    #[error("Could not write precached tokens on chain with id {0} to the database")]
    WriteTokens(i32, #[source] WriteDbError),
    #[error("Could not write precached pools on chain with id {0} to the database")]
    WritePools(i32, #[source] WriteDbError),
}

async fn precache_tokens_and_pools(
    chain_id: i32,
    amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
    db: Arc<Db>,
) -> Result<(u64, u64), PrecacheTokensAndPoolsError> {
    let mut futures: FuturesUnordered<_> = amm_subgraph_clients
        .iter()
        .map(|client| client.fetch_all_pools())
        .collect();

    let mut resolved_tokens = HashMap::new();
    let mut resolved_pools = HashMap::new();
    while let Some(result) = futures.next().await {
        let pools = result.map_err(|err| PrecacheTokensAndPoolsError::Subgraph(chain_id, err))?;
        for (address, pool) in pools.into_iter() {
            let token0 = pool.token0.clone();
            resolved_tokens.insert(
                token0.address,
                Token {
                    decimals: token0.decimals,
                    name: token0.name,
                    symbol: token0.symbol,
                },
            );

            let token1 = pool.token1.clone();
            resolved_tokens.insert(
                token1.address,
                Token {
                    decimals: token1.decimals,
                    name: token1.name,
                    symbol: token1.symbol,
                },
            );

            resolved_pools.insert(
                address,
                Pool {
                    amm: pool.amm,
                    fee: pool.fee,
                    token0: PoolToken {
                        address: pool.token0.address,
                        decimals: pool.token0.decimals,
                        symbol: pool.token0.symbol,
                        name: pool.token0.name,
                    },
                    token1: PoolToken {
                        address: pool.token1.address,
                        decimals: pool.token1.decimals,
                        symbol: pool.token1.symbol,
                        name: pool.token1.name,
                    },
                },
            );
        }
    }

    let precached_tokens = db
        .write_tokens(chain_id, resolved_tokens)
        .await
        .map_err(|err| PrecacheTokensAndPoolsError::WriteTokens(chain_id, err))?;
    let precached_pools = db
        .write_pools(chain_id, resolved_pools)
        .await
        .map_err(|err| PrecacheTokensAndPoolsError::WritePools(chain_id, err))?;

    Ok((precached_tokens, precached_pools))
}
