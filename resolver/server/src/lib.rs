mod db;
mod resolvers;
mod routes;
mod types;

use std::{collections::HashMap, sync::Arc, time::Duration};

use metrom_commons::{
    clients::defillama::{DefiLlamaClient, DEFILLAMA_COINS_API_URL},
    subgraphs::{
        amms::{
            algebra_integral::AlgebraIntegralPricingSubgraphClient, carbon::CarbonPricingSubgraphClient, croc::CrocPricingSubgraphClient, curve::CurveBaseTokenSubgraphClient, nuri::NuriPricingSubgraphClient, pancake_v3::PancakeV3PricingSubgraphClient, uniswap_v3::UniswapV3PricingSubgraphClient, velodrome::VelodromePricingSubgraphClient, BaseTokenAmmSubgraphClient, PriceableAmmSubgraphClient
        },
        gmx_v1::GmxV1SubgraphClient,
        liquity_v2::LiquityV2SubgraphClient,
    },
    types::amm::Amm,
    warp::{handle_rejection, trace_route_success},
};
use metrom_resolver_commons::{ResolveAmmPoolsQuery, ResolveTokensQuery};
use resolvers::{blocks::BlocksResolver, gmx_v1::GmxV1Resolver, liquity_v2::LiquityV2Resolver};
use warp::Filter;

use crate::{
    db::Db,
    resolvers::{amms::AmmResolver, prices::PricesResolver, tokens::TokensResolver},
    types::{BlocksResolverConfig, ChainCallContext, Config, Resolvers},
};

const MAX_BODY_SIZE_BYTES: u64 = 1024 * 32;
const RPC_MAX_RPS: u32 = 3;
const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
const SUBGRAPH_MAX_RPS: u32 = 3;
const SUBGRAPH_PAGE_SIZE: usize = 1000;

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Arc::new(
        Db::connect(config.db.connection_string, config.db.ca_certificate_path)
            .await
            .expect("Could not connect to the database"),
    );

    let prices_cache_ttl = Duration::from_secs(config.caching.pricing_cache_duration_seconds);
    let tvl_cache_ttl = Duration::from_secs(config.caching.tvl_cache_duration_seconds);
    let liquidity_cache_ttl = Duration::from_secs(config.caching.liquidity_cache_duration_seconds);
    let liquity_v2_collaterals_cache_ttl =
        Duration::from_secs(config.caching.liquity_v2_collaterals_cache_duration_seconds);
    let gmx_v1_collaterals_cache_ttl =
        Duration::from_secs(config.caching.gmx_v1_collaterals_cache_duration_seconds);
    let blocks_at_timestamp_cache_ttl =
        Duration::from_secs(config.caching.blocks_at_timestamp_cache_duration_seconds);
    let liquidities_by_addresses_cache_ttl = Duration::from_secs(
        config
            .caching
            .liquidities_by_addresses_cache_duration_seconds,
    );

    let defillama_client = Arc::new(
        DefiLlamaClient::new(DEFILLAMA_COINS_API_URL.into())
            .expect("Could not instantiate DefiLlama client"),
    );

    let mut call_context = HashMap::new();
    for (chain_id, chain_config) in config.chains.into_iter() {
        let mut priceable_amm_subgraph_clients: Vec<Box<dyn PriceableAmmSubgraphClient>> = vec![];
        let mut base_token_amm_subgraph_clients: Vec<Box<dyn BaseTokenAmmSubgraphClient>> = vec![];
        for (dex, amm_configs) in chain_config.dexes.into_iter() {
            for amm_config in amm_configs.into_iter() {
                match amm_config.amm {
                    Amm::UniswapV3 => {
                        priceable_amm_subgraph_clients.push(Box::new(
                            UniswapV3PricingSubgraphClient::new(
                                dex.clone(),
                                amm_config.subgraph_url,
                                amm_config.supports_get_all_pools_with_tvl,
                                amm_config.pool_id_algorithm,
                                amm_config.fee_unit,
                                SUBGRAPH_TIMEOUT,
                                SUBGRAPH_MAX_RPS,
                                SUBGRAPH_PAGE_SIZE
                            )
                            .unwrap_or_else(|err| {
                                panic!(
                                    "Could not get Uniswap v3 pricing subgraph client for dex {dex} on chain with id {chain_id}: {err:?}",
                                )
                            })
                        ));
                    }
                    Amm::AlgebraIntegral => {
                        priceable_amm_subgraph_clients.push(Box::new(
                            AlgebraIntegralPricingSubgraphClient::new(
                                dex.clone(),
                                amm_config.subgraph_url,
                                amm_config.supports_get_all_pools_with_tvl,
                                amm_config.pool_id_algorithm,
                                amm_config.fee_unit,
                                SUBGRAPH_TIMEOUT,
                                SUBGRAPH_MAX_RPS,
                                SUBGRAPH_PAGE_SIZE
                            )
                            .unwrap_or_else(|err| {
                                panic!(
                                    "Could not get Algebra Integral subgraph client for dex {dex} on chain with id {chain_id}: {err:?}",
                                )
                            }),
                        ));
                    }
                    Amm::Croc => {
                        priceable_amm_subgraph_clients.push(Box::new(
                            CrocPricingSubgraphClient::new(
                                dex.clone(),
                                amm_config.subgraph_url,
                                amm_config.supports_get_all_pools_with_tvl,
                                amm_config.pool_id_algorithm,
                                amm_config.fee_unit,
                                SUBGRAPH_TIMEOUT,
                                SUBGRAPH_MAX_RPS,
                                SUBGRAPH_PAGE_SIZE
                            )
                            .unwrap_or_else(|err| {
                                panic!(
                                    "Could not get Croc subgraph client for dex {dex} on chain with id {chain_id}: {err:?}",
                                )
                            }),
                        ));
                    }
                    Amm::Curve => {
                        base_token_amm_subgraph_clients.push(Box::new(
                            CurveBaseTokenSubgraphClient::new(
                                dex.clone(),
                                amm_config.subgraph_url,
                                SUBGRAPH_TIMEOUT,
                                SUBGRAPH_MAX_RPS,
                                SUBGRAPH_PAGE_SIZE
                            )
                            .unwrap_or_else(|err| {
                                panic!(
                                    "Could not get Curve subgraph client for dex {dex} on chain with id {chain_id}: {err:?}",
                                )
                            }),
                        ));
                    }
                    Amm::Carbon => {
                        priceable_amm_subgraph_clients.push(Box::new(
                            CarbonPricingSubgraphClient::new(
                                dex.clone(),
                                amm_config.subgraph_url,
                                amm_config.supports_get_all_pools_with_tvl,
                                SUBGRAPH_TIMEOUT,
                                SUBGRAPH_MAX_RPS,
                                SUBGRAPH_PAGE_SIZE
                            )
                            .unwrap_or_else(|err| {
                                panic!(
                                    "Could not get Carbon subgraph client for dex {dex} on chain with id {chain_id}: {err:?}",
                                )
                            }),
                        ));
                    }
                    Amm::Nuri => {
                        priceable_amm_subgraph_clients.push(Box::new(
                            NuriPricingSubgraphClient::new(
                                dex.clone(),
                                amm_config.subgraph_url,
                                amm_config.supports_get_all_pools_with_tvl,
                                // TODO: consider setting an AMM pool id algorithm for Nuri
                                None,
                                amm_config.fee_unit,
                                SUBGRAPH_TIMEOUT,
                                SUBGRAPH_MAX_RPS,
                                SUBGRAPH_PAGE_SIZE
                            )
                            .unwrap_or_else(|err| {
                                panic!(
                                    "Could not get Nuri subgraph client for dex {dex} on chain with id {chain_id}: {err:?}",
                                )
                            }),
                        ));
                    }
                    Amm::Velodrome => {
                        priceable_amm_subgraph_clients.push(Box::new(
                            VelodromePricingSubgraphClient::new(
                                dex.clone(),
                                amm_config.subgraph_url,
                                amm_config.supports_get_all_pools_with_tvl,
                                // TODO: consider setting an AMM pool id algorithm for Velodrome
                                None,
                                amm_config.fee_unit,
                                SUBGRAPH_TIMEOUT,
                                SUBGRAPH_MAX_RPS,
                                SUBGRAPH_PAGE_SIZE
                            )
                            .unwrap_or_else(|err| {
                                panic!(
                                    "Could not get Velodrome subgraph client for dex {dex} on chain with id {chain_id}: {err:?}",
                                )
                            }),
                        ));
                    }
                    Amm::PancakeV3 => {
                        priceable_amm_subgraph_clients.push(Box::new(
                            PancakeV3PricingSubgraphClient::new(
                                dex.clone(),
                                amm_config.subgraph_url,
                                amm_config.supports_get_all_pools_with_tvl,
                                amm_config.pool_id_algorithm,
                                amm_config.fee_unit,
                                SUBGRAPH_TIMEOUT,
                                SUBGRAPH_MAX_RPS,
                                SUBGRAPH_PAGE_SIZE
                            )
                            .unwrap_or_else(|err| {
                                panic!(
                                    "Could not get Pancake v3 subgraph client for dex {dex} on chain with id {chain_id}: {err:?}",
                                )
                            }),
                        ));
                    }
                };
            }
        }
        let priceable_amm_subgraph_clients = Arc::new(priceable_amm_subgraph_clients);
        let base_token_amm_subgraph_clients = Arc::new(base_token_amm_subgraph_clients);

        let mut liquity_v2_subgraph_clients = vec![];
        for (brand, subgraph_url) in chain_config.liquity_v2s.into_iter() {
            liquity_v2_subgraph_clients.push(
                    LiquityV2SubgraphClient::new(brand.clone(), subgraph_url, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE)
                    .unwrap_or_else(|err| {
                        panic!(
                            "Could not get Liquity v2 subgraph client for brand {brand} on chain with id {chain_id}: {err:?}",
                        )
                    }),
                );
        }
        let liquity_v2_subgraph_clients = Arc::new(liquity_v2_subgraph_clients);

        let mut gmx_v1_subgraph_clients = vec![];
        for (brand, subgraph_url) in chain_config.gmx_v1s.into_iter() {
            gmx_v1_subgraph_clients.push(
                    GmxV1SubgraphClient::new(brand.clone(), subgraph_url, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE)
                    .unwrap_or_else(|err| {
                        panic!(
                            "Could not get GMX v1 subgraph client for brand {brand} on chain with id {chain_id}: {err:?}",
                        )
                    }),
                );
        }
        let gmx_v1_subgraph_clients = Arc::new(gmx_v1_subgraph_clients);

        let token_resolver = TokensResolver::new(
            chain_id,
            db.clone(),
            chain_config.rpc_url.clone(),
            chain_config.multicall3_address,
        )
        .unwrap_or_else(|err| {
            panic!("Could not initialize tokens resolver for chain with id {chain_id}: {err:?}")
        });

        let amm_resolver = AmmResolver::new(
            chain_id,
            db.clone(),
            priceable_amm_subgraph_clients.clone(),
            base_token_amm_subgraph_clients.clone(),
            chain_config.base_tokens.keys().copied().collect(),
            prices_cache_ttl,
            tvl_cache_ttl,
            liquidity_cache_ttl,
            liquidities_by_addresses_cache_ttl,
            chain_config.pricing.minimum_base_token_usd_liquidity,
        );

        let prices_resolver = PricesResolver::new(
            chain_id,
            prices_cache_ttl,
            chain_config.base_tokens,
            defillama_client.clone(),
            priceable_amm_subgraph_clients.clone(),
        );

        let liquity_v2_resolver = LiquityV2Resolver::new(
            chain_id,
            liquity_v2_collaterals_cache_ttl,
            liquity_v2_subgraph_clients,
        );

        let gmx_v1_resolver = GmxV1Resolver::new(
            chain_id,
            gmx_v1_collaterals_cache_ttl,
            gmx_v1_subgraph_clients,
        );

        let blocks_resolver = match chain_config.blocks_resolver {
            BlocksResolverConfig::Rpc {
                latest_safe_block_offset,
                max_batch_call_size,
            } => BlocksResolver::new_rpc_based(
                blocks_at_timestamp_cache_ttl,
                chain_id,
                chain_config.rpc_url,
                latest_safe_block_offset,
                RPC_MAX_RPS,
                max_batch_call_size,
            )
            .await
            .expect("Could not instantiate RPC-based blocks resolver"),
            BlocksResolverConfig::Subgraph {
                subgraph_url,
                latest_safe_block_offset,
            } => BlocksResolver::new_subgraph_based(
                blocks_at_timestamp_cache_ttl,
                subgraph_url,
                latest_safe_block_offset,
                SUBGRAPH_TIMEOUT,
                SUBGRAPH_MAX_RPS,
            )
            .expect("Could not instantiate subgraph-based blocks resolver"),
        };

        call_context.insert(
            chain_id,
            ChainCallContext {
                resolvers: Resolvers {
                    tokens: token_resolver,
                    prices: prices_resolver,
                    amms: amm_resolver,
                    liquity_v2s: liquity_v2_resolver,
                    gmx_v1s: gmx_v1_resolver,
                    blocks: blocks_resolver,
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
        .and(warp::query::<ResolveTokensQuery>())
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
        .and(warp::query::<ResolveAmmPoolsQuery>())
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
            "/v1/resolvers/amms/pools-with-usd-tvls/$chainId/$dex",
        ));

    let amm_pools_liquidities_by_addresses_resolver = v1_amm_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("liquidities-by-addresses"))
        .and(warp::body::json())
        .and_then(routes::amms::pools::get_liquidities_by_addresses)
        .with(trace_route_success(
            "/v1/resolvers/amms/liquidities-by-addresses",
        ));

    let v1_liquity_v2_resolvers_filter = v1_resolvers_filter.clone().and(warp::path("liquity-v2"));

    let liquity_v2_collaterals_resolver = v1_liquity_v2_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("collaterals"))
        .and(warp::body::json())
        .and_then(routes::liquity_v2::collaterals::resolve)
        .with(trace_route_success("/v1/resolvers/liquity-v2/collaterals"));

    let v1_gmx_v1_resolvers_filter = v1_resolvers_filter.clone().and(warp::path("gmx-v1"));

    let gmx_v1_collaterals_resolver = v1_gmx_v1_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("collaterals"))
        .and(warp::body::json())
        .and_then(routes::gmx_v1::collaterals::resolve)
        .with(trace_route_success("/v1/resolvers/gmx-v1/collaterals"));

    let latest_safe_blocks_resolver = v1_resolvers_filter
        .clone()
        .and(warp::get())
        .and(warp::path!("blocks" / i32 / "latest-safe"))
        .and_then(routes::blocks::resolve_latest_safe)
        .with(trace_route_success(
            "/v1/resolvers/blocks/$chainId/latest-safe",
        ));

    let blocks_at_timestamp_resolver = v1_resolvers_filter
        .clone()
        .and(warp::get())
        .and(warp::path!("blocks" / i32 / i64))
        .and_then(routes::blocks::resolve_at)
        .with(trace_route_success(
            "/v1/resolvers/blocks/{chainId}/{timestamp}",
        ));

    warp::serve(
        tokens_resolver
            .or(prices_resolver)
            .or(amm_pools_resolver)
            .or(amm_pool_tvls_resolver)
            .or(amm_pools_with_usd_tvls_resolver)
            .or(amm_pools_liquidities_by_addresses_resolver)
            .or(liquity_v2_collaterals_resolver)
            .or(gmx_v1_collaterals_resolver)
            .or(latest_safe_blocks_resolver)
            .or(blocks_at_timestamp_resolver)
            .recover(handle_rejection),
    )
    .run((config.api.host, config.api.port))
    .await;
}
