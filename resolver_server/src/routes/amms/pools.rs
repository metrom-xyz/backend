use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::U256;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use futures::{
    TryFutureExt,
    stream::{FuturesUnordered, StreamExt},
};
use metrom_commons::{
    http::ApiError,
    types::{ByChainTypeAndId, address::Address, amm_pool_id::AmmPoolId, chain_type::ChainType},
};
use metrom_resolver_commons::{
    ActiveTick, ActiveTickAndLiquidityInRange, AmmPool, LiquidityInRange, ResolveAmmPoolsQuery,
    Tick, TickRange,
};
use reqwest_middleware::reqwest::StatusCode;

use crate::types::CallContext;

pub async fn resolve(
    State(call_context): State<Arc<CallContext>>,
    Query(query): Query<ResolveAmmPoolsQuery>,
    Json(body): Json<ByChainTypeAndId<Vec<AmmPoolId>>>,
) -> Result<Json<ByChainTypeAndId<HashMap<AmmPoolId, AmmPool>>>, ApiError> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, addresses) in chains {
            let chain_resolvers = &call_context
                .by_chain_type_and_id(chain_type, chain_id)
                .map_err(|cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: format!(
                        "Unsupported chain with type {chain_type} and id {chain_id}"
                    ),
                    cause: Some(cause),
                })?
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
        let (chain_type, chain_id, resolved_pools) = result?;
        pools
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(resolved_pools.into_iter());
    }

    Ok(Json(pools))
}

pub async fn get_all_with_usd_tvls(
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, dex)): Path<(ChainType, i32, String)>,
) -> Result<Json<HashMap<AmmPoolId, AmmPool>>, ApiError> {
    let chain_context = call_context
        .by_chain_type_and_id(chain_type, chain_id)
        .map_err(|cause| ApiError {
            status: StatusCode::BAD_REQUEST,
            message: format!("Unsupported chain with type {chain_type} and id {chain_id}"),
            cause: Some(cause),
        })?;

    let pools = chain_context
        .resolvers
        .amm
        .resolve_all_pools_with_usd_tvl(
            dex,
            &call_context.coingecko_resolver,
            &chain_context.resolvers.prices,
        )
        .await?;

    Ok(Json(pools))
}

pub async fn get_liquidities_by_addresses(
    State(call_context): State<Arc<CallContext>>,
    Json(body): Json<ByChainTypeAndId<HashMap<AmmPoolId, Vec<Address>>>>,
) -> Result<Json<ByChainTypeAndId<HashMap<AmmPoolId, HashMap<Address, U256>>>>, ApiError> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, addresses_by_pool_id) in chains {
            let chain_resolvers = &call_context
                .by_chain_type_and_id(chain_type, chain_id)
                .map_err(|cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: format!(
                        "Unsupported chain with type {chain_type} and id {chain_id}"
                    ),
                    cause: Some(cause),
                })?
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
        let (chain_type, chain_id, resolved_liquidities_by_addresses) = result?;
        liquidities_by_addresses
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .extend(resolved_liquidities_by_addresses.into_iter());
    }

    Ok(Json(liquidities_by_addresses))
}

pub async fn get_active_tick_and_liquidities_in_ranges(
    State(call_context): State<Arc<CallContext>>,
    Json(body): Json<ByChainTypeAndId<HashMap<AmmPoolId, Vec<TickRange>>>>,
) -> Result<
    Json<ByChainTypeAndId<HashMap<AmmPoolId, HashMap<TickRange, ActiveTickAndLiquidityInRange>>>>,
    ApiError,
> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, ranges) in chains {
            let chain_resolvers = &call_context
                .by_chain_type_and_id(chain_type, chain_id)
                .map_err(|cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: format!(
                        "Unsupported chain with type {chain_type} and id {chain_id}"
                    ),
                    cause: Some(cause),
                })?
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
        let (chain_type, chain_id, resolved_active_tick_and_liquidities_by_ranges) = result?;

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

    Ok(Json(active_tick_and_liquidities_by_ranges))
}

pub async fn get_active_ticks(
    State(call_context): State<Arc<CallContext>>,
    Json(body): Json<ByChainTypeAndId<Vec<AmmPoolId>>>,
) -> Result<Json<ByChainTypeAndId<HashMap<AmmPoolId, ActiveTick>>>, ApiError> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, pools) in chains {
            let chain_resolvers = &call_context
                .by_chain_type_and_id(chain_type, chain_id)
                .map_err(|cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: format!(
                        "Unsupported chain with type {chain_type} and id {chain_id}"
                    ),
                    cause: Some(cause),
                })?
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
        let (chain_type, chain_id, active_ticks) = result?;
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

    Ok(Json(resolved))
}

pub async fn get_ticks_in_ranges(
    State(call_context): State<Arc<CallContext>>,
    Json(body): Json<ByChainTypeAndId<HashMap<AmmPoolId, Vec<TickRange>>>>,
) -> Result<Json<ByChainTypeAndId<HashMap<AmmPoolId, HashMap<TickRange, Vec<Tick>>>>>, ApiError> {
    let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
    for (chain_type, chains) in body {
        for (chain_id, ranges) in chains {
            let chain_resolvers = &call_context
                .by_chain_type_and_id(chain_type, chain_id)
                .map_err(|cause| ApiError {
                    status: StatusCode::BAD_REQUEST,
                    message: format!(
                        "Unsupported chain with type {chain_type} and id {chain_id}"
                    ),
                    cause: Some(cause),
                })?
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
        let (chain_type, chain_id, resolved_ticks_in_ranges) = result?;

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

    Ok(Json(ticks_in_ranges))
}
