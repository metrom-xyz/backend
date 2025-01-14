#![deny(elided_lifetimes_in_paths)]

mod db;
mod defillama;
mod errors;
mod resolvers;
mod routes;
mod subgraph;
mod types;

use std::{collections::HashMap, sync::Arc, time::Duration};

use db::WriteDbError;
use defillama::{DefiLlamaClient, DEFILLAMA_COINS_API_URL};
use futures::stream::{FuturesUnordered, StreamExt};
use metrom_commons::tracing::warp::{handle_rejection, trace_route_success};
use metrom_resolver_commons::{AmmPool, Token};
use resolvers::liquity_v2::debt::LiquityV2DebtResolver;
use subgraph::amm::AmmSubgraphClientError;
use thiserror::Error;
use warp::Filter;

use crate::{
    db::Db,
    resolvers::{
        amms::{pools::AmmPoolsResolver, tvls::AmmPoolTvlsResolver},
        prices::PricesResolver,
        tokens::TokensResolver,
    },
    subgraph::{amm::AmmSubgraphClient, liquity_v2::LiquityV2SubgraphClient},
    types::{AmmResolvers, ChainCallContext, Config, LiquityV2Resolvers, Resolvers},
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

    let prices_cache_ttl = Duration::from_secs(config.caching.pricing_cache_duration_seconds);
    let liquity_v2_debts_cache_ttl =
        Duration::from_secs(config.caching.liquity_v2_debts_cache_duration_seconds);

    let defillama_client = Arc::new(
        DefiLlamaClient::new(DEFILLAMA_COINS_API_URL.into())
            .expect("Could not instantiate DefiLlama client"),
    );

    let mut call_context = HashMap::new();
    for (chain_id, chain_config) in config.chains.into_iter() {
        let mut amm_subgraph_clients = vec![];
        for (dex, amm_configs) in chain_config.dexes.into_iter() {
            for amm_config in amm_configs.into_iter() {
                amm_subgraph_clients.push(
                    AmmSubgraphClient::new(dex.clone(), amm_config.amm, amm_config.fee_unit, amm_config.subgraph_url)
                    .unwrap_or_else(|err| {
                        panic!(
                            "Could not get AMM subgraph client for dex {} with AMM {} on chain with id {}: {:?}",
                            dex, amm_config.amm, chain_id, err
                        )
                    }),
                );
            }
        }
        let amm_subgraph_clients = Arc::new(amm_subgraph_clients);

        let mut liquity_v2_subgraph_clients = vec![];
        for (brand, subgraph_url) in chain_config.liquity_v2s.into_iter() {
            liquity_v2_subgraph_clients.push(
                    LiquityV2SubgraphClient::new(brand.clone(), subgraph_url)
                    .unwrap_or_else(|err| {
                        panic!(
                            "Could not get Liquity v2 subgraph client for brand {} on chain with id {}: {:?}",
                            brand , chain_id, err
                        )
                    }),
                );
        }
        let liquity_v2_subgraph_clients = Arc::new(liquity_v2_subgraph_clients);

        let (precached_tokens, precached_amm_pools) =
            precache(chain_id, amm_subgraph_clients.clone(), db.clone())
                .await
                .unwrap_or_else(|err| {
                    panic!(
                        "Could not precache tokens and pools on chain with id {}: {:?}",
                        chain_id, err
                    )
                });
        tracing::info!("Precached {precached_tokens} tokens and {precached_amm_pools} AMM pools in chain with id {chain_id}");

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

        let amm_pools_resolver = AmmPoolsResolver::new(
            chain_id,
            db.clone(),
            amm_subgraph_clients.clone(),
            prices_cache_ttl,
        )
        .unwrap_or_else(|err| {
            panic!(
                "Could not initialize AMM pools resolver for chain with id {}: {:?}",
                chain_id, err
            )
        });

        let prices_resolver = PricesResolver::new(
            chain_id,
            prices_cache_ttl,
            chain_config.base_tokens,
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

        let amm_pool_tvls_resolver =
            AmmPoolTvlsResolver::new(chain_id, prices_cache_ttl, amm_subgraph_clients)
                .unwrap_or_else(|err| {
                    panic!(
                        "Could not initialize AMM pool TVLs resolver for chain with id {}: {:?}",
                        chain_id, err
                    )
                });

        let liquity_v2_debts_resolver = LiquityV2DebtResolver::new(
            chain_id,
            liquity_v2_debts_cache_ttl,
            liquity_v2_subgraph_clients,
        )
        .unwrap_or_else(|err| {
            panic!(
                "Could not initialize Liquity v2 debts resolver for chain with id {}: {:?}",
                chain_id, err
            )
        });

        call_context.insert(
            chain_id,
            ChainCallContext {
                resolvers: Resolvers {
                    tokens: token_resolver,
                    prices: prices_resolver,
                    amms: AmmResolvers {
                        pools: amm_pools_resolver,
                        tvls: amm_pool_tvls_resolver,
                    },
                    liquity_v2s: LiquityV2Resolvers {
                        debts: liquity_v2_debts_resolver,
                    },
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
        .and_then(routes::tokens::resolve)
        .with(trace_route_success("/v1/resolvers/tokens"));

    let prices_resolver = v1_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("prices"))
        .and(warp::body::json())
        .and_then(routes::prices::resolve)
        .with(trace_route_success("/v1/resolvers/prices"));

    let v1_amm_resolvers_filter = v1_resolvers_filter.clone().and(warp::path("amms"));

    let amm_pools_resolver = v1_amm_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("pools"))
        .and(warp::query::<routes::amms::pools::ResolveQuery>())
        .and(warp::body::json())
        .and_then(routes::amms::pools::resolve)
        .with(trace_route_success("/v1/resolvers/amms/pools"));

    let amm_pool_tvls_resolver = v1_amm_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("tvls"))
        .and(warp::body::json())
        .and_then(routes::amms::tvls::resolve)
        .with(trace_route_success("/v1/resolvers/amms/tvls"));

    let amm_pools_with_usd_tvls_resolver = v1_amm_resolvers_filter
        .clone()
        .and(warp::get())
        .and(warp::path!("pools-with-usd-tvls" / i32 / String))
        .and_then(routes::amms::pools::get_all_with_usd_tvls)
        .with(trace_route_success(
            "/v1/resolvers/amms/pools-with-usd-tvls/{chainId}/{dex}",
        ));

    let v1_liquity_v2_resolvers_filter = v1_resolvers_filter.and(warp::path("liquity-v2"));

    let liquity_v2_debts_resolver = v1_liquity_v2_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("debts"))
        .and(warp::body::json())
        .and_then(routes::liquity_v2::debts::resolve)
        .with(trace_route_success("/v1/resolvers/liquity-v2/debts"));

    warp::serve(
        tokens_resolver
            .or(prices_resolver)
            .or(amm_pools_resolver)
            .or(amm_pool_tvls_resolver)
            .or(amm_pools_with_usd_tvls_resolver)
            .or(liquity_v2_debts_resolver)
            .recover(handle_rejection),
    )
    .run((config.api.host, config.api.port))
    .await;
}

#[derive(Error, Debug)]
pub enum PrecacheError {
    #[error("Could not fetch all AMM pools from subgraph on chain with id {0}")]
    AmmPoolsSubgraph(i32, #[source] AmmSubgraphClientError),
    #[error("Could not write precached tokens on chain with id {0} to the database")]
    WriteTokens(i32, #[source] WriteDbError),
    #[error("Could not write precached AMM pools on chain with id {0} to the database")]
    WriteAmmPools(i32, #[source] WriteDbError),
}

async fn precache(
    chain_id: i32,
    amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
    db: Arc<Db>,
) -> Result<(u64, u64), PrecacheError> {
    let mut futures: FuturesUnordered<_> = amm_subgraph_clients
        .iter()
        .map(|client| client.fetch_all_pools())
        .collect();

    let mut resolved_tokens = HashMap::new();
    let mut resolved_pools = HashMap::new();
    while let Some(result) = futures.next().await {
        let pools = result.map_err(|err| PrecacheError::AmmPoolsSubgraph(chain_id, err))?;
        for (address, pool) in pools.into_iter() {
            for token in pool.tokens.iter() {
                resolved_tokens.insert(
                    token.address,
                    Token {
                        decimals: token.decimals,
                        name: token.name.clone(),
                        symbol: token.symbol.clone(),
                    },
                );
            }

            resolved_pools.insert(
                address,
                AmmPool {
                    dex: pool.dex,
                    amm: pool.amm,
                    fee: pool.fee,
                    tokens: pool.tokens,
                },
            );
        }
    }

    let precached_tokens = db
        .write_tokens(chain_id, resolved_tokens)
        .await
        .map_err(|err| PrecacheError::WriteTokens(chain_id, err))?;
    let precached_amm_pools = db
        .write_amm_pools(chain_id, resolved_pools)
        .await
        .map_err(|err| PrecacheError::WriteAmmPools(chain_id, err))?;

    Ok((precached_tokens, precached_amm_pools))
}
