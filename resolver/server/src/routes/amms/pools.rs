use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::U256;
use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{
    types::{ByChainTypeAndId, address::Address, amm_pool_id::AmmPoolId, chain_type::ChainType},
    unwrap_or_api_error,
};
use metrom_resolver_commons::{
    ActiveTick, ActiveTickAndLiquidityInRange, AmmPool, LiquidityInRange, ResolveAmmPoolsQuery,
    Tick, TickRange,
};
use reqwest::StatusCode;
use warp::{Rejection, Reply};

use crate::types::CallContext;

pub async fn resolve(
    call_context: Arc<CallContext>,
    query: ResolveAmmPoolsQuery,
    body: ByChainTypeAndId<Vec<AmmPoolId>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body.into_iter() {
        for (chain_id, addresses) in chains.into_iter() {
            let chain_resolvers = &unwrap_or_api_error!(
                call_context.by_chain_type_and_id(chain_type, chain_id),
                StatusCode::BAD_REQUEST,
                "Unsupported chain with type {chain_type} and id {chain_id}"
            )
            .resolvers;

            futures.push(
                chain_resolvers
                    .amm
                    .resolve_pools(
                        addresses.into_iter().collect(),
                        &call_context.coingecko_resolver,
                        &chain_resolvers.prices,
                        query.with_usd_tvls.unwrap_or(false),
                        query.with_liquidity.unwrap_or(false),
                    )
                    .map_ok(move |pools| (chain_type, chain_id, pools)),
            );
        }
    }

    let mut pools: ByChainTypeAndId<HashMap<AmmPoolId, AmmPool>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_pools) = unwrap_or_api_error!(
            result,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not resolve pools"
        );
        pools
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(resolved_pools.into_iter());
    }

    Ok(warp::reply::json(&pools))
}

pub async fn get_all_with_usd_tvls(
    call_context: Arc<CallContext>,
    chain_type: ChainType,
    chain_id: i32,
    dex: String,
) -> Result<impl Reply, Rejection> {
    let chain_context = unwrap_or_api_error!(
        call_context.by_chain_type_and_id(chain_type, chain_id),
        StatusCode::BAD_REQUEST,
        "Unsupported chain with type {chain_type} and id {chain_id}"
    );

    Ok(warp::reply::json(&unwrap_or_api_error!(
        chain_context
            .resolvers
            .amm
            .resolve_all_pools_with_usd_tvl(
                dex,
                &call_context.coingecko_resolver,
                &chain_context.resolvers.prices
            )
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not resolve all pools with USD TVL"
    )))
}

pub async fn get_liquidities_by_addresses(
    call_context: Arc<CallContext>,
    body: ByChainTypeAndId<HashMap<AmmPoolId, Vec<Address>>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body.into_iter() {
        for (chain_id, addresses_by_pool_id) in chains.into_iter() {
            let chain_resolvers = &unwrap_or_api_error!(
                call_context.by_chain_type_and_id(chain_type, chain_id),
                StatusCode::BAD_REQUEST,
                "Unsupported chain with type {chain_type} and id {chain_id}"
            )
            .resolvers;

            let addresses_by_pool_id: HashMap<AmmPoolId, HashSet<Address>> = addresses_by_pool_id
                .into_iter()
                .map(|(pool_id, addresses)| {
                    let deduped_addresses: HashSet<Address> = addresses.into_iter().collect();
                    (pool_id, deduped_addresses)
                })
                .collect();

            futures.push(
                chain_resolvers
                    .amm
                    .resolve_liquidities_by_addresses(addresses_by_pool_id)
                    .map_ok(move |liquidities| (chain_type, chain_id, liquidities)),
            );
        }
    }

    let mut liquidities_by_addresses: ByChainTypeAndId<HashMap<AmmPoolId, HashMap<Address, U256>>> =
        HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_liquidities_by_addresses) = unwrap_or_api_error!(
            result,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not resolve liquidities by addresses"
        );
        liquidities_by_addresses
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(resolved_liquidities_by_addresses.into_iter());
    }

    Ok(warp::reply::json(&liquidities_by_addresses))
}

pub async fn get_active_tick_and_liquidities_in_ranges(
    call_context: Arc<CallContext>,
    body: ByChainTypeAndId<HashMap<AmmPoolId, Vec<TickRange>>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, ranges) in chains {
            let chain_resolvers = &unwrap_or_api_error!(
                call_context.by_chain_type_and_id(chain_type, chain_id),
                StatusCode::BAD_REQUEST,
                "Unsupported chain with type {chain_type} and id {chain_id}"
            )
            .resolvers;

            let ranges_by_pool_id: HashMap<AmmPoolId, HashSet<TickRange>> = ranges
                .into_iter()
                .map(|(pool_id, ranges)| {
                    let deduped_ranges: HashSet<TickRange> = ranges.into_iter().collect();
                    (pool_id, deduped_ranges)
                })
                .collect();

            futures.push(
                chain_resolvers
                    .amm
                    .resolve_active_ticks_and_liquidities_in_ranges(ranges_by_pool_id)
                    .map_ok(move |liquidities| (chain_type, chain_id, liquidities)),
            );
        }
    }

    let mut active_tick_and_liquidities_by_ranges: ByChainTypeAndId<
        HashMap<AmmPoolId, HashMap<TickRange, ActiveTickAndLiquidityInRange>>,
    > = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_active_tick_and_liquidities_by_ranges) = unwrap_or_api_error!(
            result,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not resolve liquidities by ranges"
        );

        let by_chain_type_and_id = active_tick_and_liquidities_by_ranges
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default();

        for (pool, ranges) in resolved_active_tick_and_liquidities_by_ranges {
            let by_pool_id = by_chain_type_and_id.entry(pool).or_default();

            for (range, active_tick_and_liquidity_in_range) in ranges {
                by_pool_id.insert(
                    range,
                    ActiveTickAndLiquidityInRange {
                        active_tick: ActiveTick {
                            idx: active_tick_and_liquidity_in_range.active_tick.idx,
                            liquidity: active_tick_and_liquidity_in_range.active_tick.liquidity,
                        },
                        liquidity_in_range: LiquidityInRange {
                            from: active_tick_and_liquidity_in_range.liquidity_in_range.from,
                            to: active_tick_and_liquidity_in_range.liquidity_in_range.to,
                            liquidity: active_tick_and_liquidity_in_range
                                .liquidity_in_range
                                .liquidity,
                        },
                    },
                );
            }
        }
    }

    Ok(warp::reply::json(&active_tick_and_liquidities_by_ranges))
}

pub async fn get_active_ticks(
    call_context: Arc<CallContext>,
    body: ByChainTypeAndId<Vec<AmmPoolId>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, pools) in chains {
            let chain_resolvers = &unwrap_or_api_error!(
                call_context.by_chain_type_and_id(chain_type, chain_id),
                StatusCode::BAD_REQUEST,
                "Unsupported chain with type {chain_type} and id {chain_id}"
            )
            .resolvers;

            futures.push(
                chain_resolvers
                    .amm
                    .resolve_active_ticks(pools.into_iter().collect())
                    .map_ok(move |active_ticks| (chain_type, chain_id, active_ticks)),
            );
        }
    }

    let mut resolved: ByChainTypeAndId<HashMap<AmmPoolId, ActiveTick>> = HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, active_ticks) = unwrap_or_api_error!(
            result,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not resolve active ticks"
        );
        resolved
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(active_ticks.into_iter().map(|(pool, tick)| {
                (
                    pool,
                    ActiveTick {
                        idx: tick.idx,
                        liquidity: tick.liquidity,
                    },
                )
            }));
    }

    Ok(warp::reply::json(&resolved))
}

pub async fn get_ticks_in_ranges(
    call_context: Arc<CallContext>,
    body: ByChainTypeAndId<HashMap<AmmPoolId, Vec<TickRange>>>,
) -> Result<impl Reply, Rejection> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, ranges) in chains {
            let chain_resolvers = &unwrap_or_api_error!(
                call_context.by_chain_type_and_id(chain_type, chain_id),
                StatusCode::BAD_REQUEST,
                "Unsupported chain with type {chain_type} and id {chain_id}"
            )
            .resolvers;

            let ranges_by_pool_id: HashMap<AmmPoolId, HashSet<TickRange>> = ranges
                .into_iter()
                .map(|(pool_id, ranges)| {
                    let deduped_ranges: HashSet<TickRange> = ranges.into_iter().collect();
                    (pool_id, deduped_ranges)
                })
                .collect();

            futures.push(
                chain_resolvers
                    .amm
                    .resolve_ticks_in_ranges(ranges_by_pool_id)
                    .map_ok(move |ticks| (chain_type, chain_id, ticks)),
            );
        }
    }

    let mut ticks_in_ranges: ByChainTypeAndId<HashMap<AmmPoolId, HashMap<TickRange, Vec<Tick>>>> =
        HashMap::new();
    while let Some(result) = futures.next().await {
        let (chain_type, chain_id, resolved_ticks_in_ranges) = unwrap_or_api_error!(
            result,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not resolve ticks in ranges"
        );

        let by_chain_type_and_id = ticks_in_ranges
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default();

        for (pool, ranges) in resolved_ticks_in_ranges {
            let by_pool_id = by_chain_type_and_id.entry(pool).or_default();

            for (range, ticks) in ranges {
                let mut processed_ticks = vec![];
                for tick in ticks {
                    processed_ticks.push(Tick {
                        idx: tick.idx,
                        liquidity_net: tick.liquidity_net,
                    });
                }
                by_pool_id.insert(range, processed_ticks);
            }
        }
    }

    Ok(warp::reply::json(&ticks_in_ranges))
}
