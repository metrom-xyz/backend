use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::U256;
use futures::{StreamExt, TryFutureExt, future::BoxFuture, stream::FuturesUnordered};
use metrom_commons::types::{address::Address, amm_pool_id::AmmPoolId, chain_type::ChainType};
use metrom_data_sources::{
    registry::DataSourcesRegistry,
    traits::amm::ticks::{ActiveTick, ActiveTickAndLiquidityInRange, Tick},
};
use metrom_resolver_commons::{AmmPool, TickRange, TokenWithAddress};
use moka::future::Cache;
use reqwest_middleware::reqwest::StatusCode;
use metrom_commons::http::ApiError;

use crate::{
    db::Db,
    resolvers::{
        prices::PricesResolver, utils::resolve_priceable_pools_tvl,
    },
};

pub struct AmmResolver {
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    all_pools_with_tvl_cache: Cache<String, HashMap<AmmPoolId, AmmPool>>,
    tvl_cache: Cache<AmmPoolId, f64>,
    active_ticks_cache: Cache<AmmPoolId, ActiveTick>,
    liquidity_cache: Cache<AmmPoolId, U256>,
    liquidities_by_addresses_cache: Cache<(AmmPoolId, Address), U256>,
    liquidities_by_ranges_cache: Cache<(AmmPoolId, i32, i32), ActiveTickAndLiquidityInRange>,
    ticks_in_ranges_cache: Cache<(AmmPoolId, i32, i32), Vec<Tick>>,
    data_sources: Arc<DataSourcesRegistry>,
    base_token_addresses: Vec<Address>,
    minimum_base_token_usd_liquidity: f64,
}

impl AmmResolver {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        chain_type: ChainType,
        chain_id: i32,
        db: Arc<Db>,
        data_sources: Arc<DataSourcesRegistry>,
        base_token_addresses: Vec<Address>,
        all_pools_with_tvl_cache_ttl: Duration,
        tvl_cache_ttl: Duration,
        liquidity_cache_ttl: Duration,
        minimum_base_token_usd_liquidity: f64,
    ) -> Self {
        Self {
            chain_type,
            chain_id,
            db,
            all_pools_with_tvl_cache: Cache::builder()
                .time_to_live(all_pools_with_tvl_cache_ttl)
                .build(),
            tvl_cache: Cache::builder().time_to_live(tvl_cache_ttl).build(),
            active_ticks_cache: Cache::builder().time_to_live(liquidity_cache_ttl).build(),
            liquidity_cache: Cache::builder().time_to_live(liquidity_cache_ttl).build(),
            liquidities_by_addresses_cache: Cache::builder()
                .time_to_live(liquidity_cache_ttl)
                .build(),
            liquidities_by_ranges_cache: Cache::builder().time_to_live(liquidity_cache_ttl).build(),
            ticks_in_ranges_cache: Cache::builder().time_to_live(liquidity_cache_ttl).build(),
            data_sources,
            base_token_addresses,
            minimum_base_token_usd_liquidity,
        }
    }

    pub async fn resolve_pools(
        &self,
        ids: HashSet<AmmPoolId>,
        prices_resolver: &PricesResolver,
        with_tvl: bool,
        with_liquidity: bool,
    ) -> Result<HashMap<AmmPoolId, AmmPool>, ApiError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }

        let mut resolved = self
            .db
            .read_amm_pools(self.chain_type, self.chain_id, &ids)
            .await
            .map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: "Could not read AMM pools from the database".into(),
                cause: Some(cause),
            })?;

        let mut unresolved_ids = vec![];
        for id in ids {
            if let Some(amm_pool) = resolved.get_mut(&id) {
                if !with_tvl {
                    continue;
                }

                if let Some(cached_tvl) = self.tvl_cache.get(&id).await {
                    amm_pool.usd_tvl = Some(cached_tvl);
                } else {
                    unresolved_ids.push(id);
                }

                if !with_liquidity {
                    continue;
                }

                if let Some(cached_liquidity) = self.liquidity_cache.get(&id).await {
                    amm_pool.liquidity = Some(cached_liquidity);
                } else {
                    unresolved_ids.push(id);
                }
            } else {
                unresolved_ids.push(id);
            }
        }

        if unresolved_ids.is_empty() {
            return Ok(resolved);
        }

        // Partition unresolved ids by whether the DB already knows their
        // dex. Known-dex ids dispatch to a single subgraph; unknown ids
        // (cold pools never seen before) fall back to a full fan-out.
        let mut dex_known_ids: HashMap<String, Vec<AmmPoolId>> = HashMap::new();
        let mut dex_unknown_ids: Vec<AmmPoolId> = Vec::new();
        for id in &unresolved_ids {
            if let Some(pool) = resolved.get(id) {
                dex_known_ids.entry(pool.dex.clone()).or_default().push(*id);
            } else {
                dex_unknown_ids.push(*id);
            }
        }

        let mut priceable_futures: FuturesUnordered<BoxFuture<'_, _>> = FuturesUnordered::new();
        let mut base_token_futures: FuturesUnordered<BoxFuture<'_, _>> = FuturesUnordered::new();

        for (dex, ids) in &dex_known_ids {
            if let Ok(data_source) =
                self.data_sources
                    .try_get_priceable_dex(self.chain_type, self.chain_id, dex)
            {
                let dex = dex.clone();
                let ids = ids.clone();
                priceable_futures.push(Box::pin(async move {
                    (dex, data_source.fetch_priceable_pools_by_ids(ids).await)
                }));
            }
            if let Ok(data_source) =
                self.data_sources
                    .try_get_base_token_dex(self.chain_type, self.chain_id, dex)
            {
                let dex = dex.clone();
                let ids = ids.clone();
                base_token_futures.push(Box::pin(async move {
                    (
                        dex,
                        data_source
                            .fetch_priceable_pools_by_ids(&self.base_token_addresses, ids)
                            .await,
                    )
                }));
            }
        }

        if !dex_unknown_ids.is_empty() {
            for (dex, data_source) in self
                .data_sources
                .priceable_dexes(self.chain_type, self.chain_id)
            {
                let dex = dex.clone();
                let ids = dex_unknown_ids.clone();
                priceable_futures.push(Box::pin(async move {
                    (dex, data_source.fetch_priceable_pools_by_ids(ids).await)
                }));
            }
            for (dex, data_source) in self
                .data_sources
                .base_token_dexes(self.chain_type, self.chain_id)
            {
                let dex = dex.clone();
                let ids = dex_unknown_ids.clone();
                base_token_futures.push(Box::pin(async move {
                    (
                        dex,
                        data_source
                            .fetch_priceable_pools_by_ids(&self.base_token_addresses, ids)
                            .await,
                    )
                }));
            }
        }

        let mut priceable_pools = HashMap::new();
        while let Some((dex, result)) = priceable_futures.next().await {
            match result {
                Ok(pools) => priceable_pools.extend(pools),
                Err(err) => {
                    tracing::warn!(
                        chain_type = %self.chain_type,
                        chain_id = self.chain_id,
                        dex = %dex,
                        error = ?err,
                        "Skipping priceable pool source after failure"
                    );
                }
            }
        }

        let mut base_token_pools = HashMap::new();
        while let Some((dex, result)) = base_token_futures.next().await {
            match result {
                Ok(pools) => base_token_pools.extend(pools),
                Err(err) => {
                    tracing::warn!(
                        chain_type = %self.chain_type,
                        chain_id = self.chain_id,
                        dex = %dex,
                        error = ?err,
                        "Skipping base token pool source after failure"
                    );
                }
            }
        }

        let mut resolved_usd_tvls = if with_tvl {
            let base_token_usd_prices = prices_resolver
                .resolve_base_token_usd_prices()
                .await;

            Some(resolve_priceable_pools_tvl(
                &priceable_pools,
                &base_token_pools,
                None,
                &base_token_usd_prices,
            ))
        } else {
            None
        };

        let mut to_cache = HashMap::new();
        for (id, pool) in priceable_pools {
            let resolved_usd_tvl = if let Some(ref mut resolved_usd_tvls) = resolved_usd_tvls {
                resolved_usd_tvls.remove(&id)
            } else {
                None
            };

            if let Some(resolved_usd_tvl) = resolved_usd_tvl {
                self.tvl_cache.insert(id, resolved_usd_tvl).await;
            }

            self.liquidity_cache.insert(id, pool.liquidity).await;

            let pool = AmmPool {
                dex: pool.dex,
                amm: pool.amm,
                liquidity_type: pool.liquidity_type,
                tokens: pool
                    .tokens
                    .into_iter()
                    .map(|token| TokenWithAddress {
                        address: token.address,
                        decimals: token.decimals,
                        symbol: token.symbol,
                        name: token.name,
                        details: None,
                    })
                    .collect(),
                fee: pool.fee,
                usd_tvl: resolved_usd_tvl,
                liquidity: Some(pool.liquidity),
            };

            resolved.insert(id, pool.clone());
            to_cache.insert(id, pool);
        }

        // TODO: this loop is basically the same as the one above, extract the logic into a function
        for (id, pool) in base_token_pools {
            let resolved_usd_tvl = if let Some(ref mut resolved_usd_tvls) = resolved_usd_tvls {
                resolved_usd_tvls.remove(&id)
            } else {
                None
            };

            if let Some(resolved_usd_tvl) = resolved_usd_tvl {
                self.tvl_cache.insert(id, resolved_usd_tvl).await;
            }

            let pool = AmmPool {
                dex: pool.dex,
                amm: pool.amm,
                liquidity_type: pool.liquidity_type,
                tokens: pool
                    .tokens
                    .into_iter()
                    .map(|token| TokenWithAddress {
                        address: token.address,
                        decimals: token.decimals,
                        symbol: token.symbol,
                        name: token.name,
                        details: None,
                    })
                    .collect(),
                fee: pool.fee,
                usd_tvl: resolved_usd_tvl,
                liquidity: Some(pool.liquidity),
            };

            resolved.insert(id, pool.clone());
            to_cache.insert(id, pool);
        }

        if let Err(err) = self
            .db
            .write_amm_pools(self.chain_type, self.chain_id, to_cache)
            .await
        {
            tracing::error!(
                "An error occurred while writing the resolved AMM pools to the database: {err:?}"
            )
        }

        Ok(resolved)
    }

    pub async fn resolve_all_pools_with_usd_tvl(
        &self,
        dex: String,
        prices_resolver: &PricesResolver,
    ) -> Result<HashMap<AmmPoolId, AmmPool>, ApiError> {
        self.all_pools_with_tvl_cache
            .try_get_with(dex.clone(), async {
                let data_source = self
                    .data_sources
                    .priceable_dexes(self.chain_type, self.chain_id)
                    .find(|(data_source_dex, data_source)| {
                        data_source.supports_get_all_pools_with_tvl() && **data_source_dex == dex
                    })
                    .map(|item| item.1.as_ref())
                    .ok_or_else(|| ApiError {
                        status: StatusCode::BAD_REQUEST,
                        message: format!("Unsupported dex {dex}"),
                        cause: None,
                    })?;

                let base_token_usd_prices = prices_resolver.resolve_base_token_usd_prices().await;

                let base_token_addresses: Vec<Address> =
                    base_token_usd_prices.keys().copied().collect();
                let pools = data_source
                    .fetch_priceable_pools_containing_tokens(base_token_addresses.clone())
                    .await
                    .map_err(|cause| ApiError {
                        status: StatusCode::INTERNAL_SERVER_ERROR,
                        message: format!(
                            "Could not fetch priceable pools containing base tokens for chain with type {} and id {}",
                            self.chain_type, self.chain_id,
                        ),
                        cause: Some(cause),
                    })?;

                let usd_tvls = resolve_priceable_pools_tvl(
                    &pools,
                    &HashMap::new(),
                    Some(self.minimum_base_token_usd_liquidity),
                    &base_token_usd_prices,
                );

                let mut resolved = HashMap::new();
                for (_, pool) in pools {
                    if let Some(usd_tvl) = usd_tvls.get(&pool.id).copied() {
                        resolved.insert(
                            pool.id,
                            AmmPool {
                                dex: pool.dex,
                                amm: pool.amm,
                                liquidity_type: pool.liquidity_type,
                                tokens: pool
                                    .tokens
                                    .into_iter()
                                    .map(|token| TokenWithAddress {
                                        address: token.address,
                                        decimals: token.decimals,
                                        symbol: token.symbol,
                                        name: token.name,
                                        details: None,
                                    })
                                    .collect(),
                                fee: pool.fee,
                                usd_tvl: Some(usd_tvl),
                                liquidity: Some(pool.liquidity),
                            },
                        );
                    }
                }

                for (id, pool) in &resolved {
                    if let Some(usd_tvl) = pool.usd_tvl {
                        self.tvl_cache.insert(*id, usd_tvl).await;
                    }
                    if let Some(liquidity) = pool.liquidity {
                        self.liquidity_cache.insert(*id, liquidity).await;
                    }
                }

                if let Err(err) = self
                    .db
                    .write_amm_pools(self.chain_type, self.chain_id, resolved.clone())
                    .await
                {
                    tracing::error!(
                        "An error occurred while writing the resolved AMM pools to the database: {err:?}"
                    )
                }

                Ok::<_, ApiError>(resolved)
            })
            .await
            .map_err(|err| ApiError {
                status: err.status,
                message: match &err.cause {
                    Some(cause) => format!("{}: {cause:#}", err.message),
                    None => err.message.clone(),
                },
                cause: None,
            })
    }

    // TODO: this is only partially right... to do this properly, we should also fetch the currently
    // active pool's tick and check if the fetched position's are currently active, and filter out
    // inactive positions. When this is implemented the name of the function should change too
    pub async fn resolve_liquidities_by_addresses(
        &self,
        addresses_by_pool: HashMap<AmmPoolId, HashSet<Address>>,
    ) -> Result<HashMap<AmmPoolId, HashMap<Address, U256>>, ApiError> {
        if addresses_by_pool.is_empty() {
            return Ok(HashMap::new());
        }

        let mut resolved: HashMap<AmmPoolId, HashMap<Address, U256>> = HashMap::new();

        let mut unresolved_addresses: HashMap<AmmPoolId, Vec<Address>> = HashMap::new();
        for (pool_id, addresses) in addresses_by_pool {
            for address in addresses {
                if let Some(liquidity) = self
                    .liquidities_by_addresses_cache
                    .get(&(pool_id, address))
                    .await
                {
                    resolved
                        .entry(pool_id)
                        .or_default()
                        .insert(address, liquidity);
                } else {
                    // still set a default value for these addresses
                    resolved
                        .entry(pool_id)
                        .or_default()
                        .insert(address, U256::ZERO);

                    unresolved_addresses
                        .entry(pool_id)
                        .or_default()
                        .push(address);
                }
            }
        }

        if unresolved_addresses.is_empty() {
            return Ok(resolved);
        }

        let mut futures: FuturesUnordered<_> = self
            .data_sources
            .priceable_dexes(self.chain_type, self.chain_id)
            .flat_map(|(_, data_source)| {
                unresolved_addresses.iter().map(|(pool_id, addresses)| {
                    data_source
                        .fetch_active_liquidity_by_addresses(*pool_id, addresses.clone())
                        .map_ok(|liquidities_by_addresses| (*pool_id, liquidities_by_addresses))
                })
            })
            .collect();

        while let Some(result) = futures.next().await {
            match result {
                Ok((pool_id, liquidities_by_owner)) => {
                    for (address, liquidity) in &liquidities_by_owner {
                        self.liquidities_by_addresses_cache
                            .insert((pool_id, *address), *liquidity)
                            .await;
                    }

                    for (owner, liquidity) in liquidities_by_owner {
                        resolved
                            .entry(pool_id)
                            .or_default()
                            .insert(owner, liquidity);
                    }
                }
                Err(err) => {
                    tracing::error!("Error while fetching liquidities by owners: {err:?}");
                }
            }
        }

        Ok(resolved)
    }

    pub async fn resolve_active_ticks_and_liquidities_in_ranges(
        &self,
        ranges_by_pool: HashMap<AmmPoolId, HashSet<TickRange>>,
    ) -> Result<HashMap<AmmPoolId, HashMap<TickRange, ActiveTickAndLiquidityInRange>>, ApiError>
    {
        if ranges_by_pool.is_empty() {
            return Ok(HashMap::new());
        }

        let mut resolved: HashMap<AmmPoolId, HashMap<TickRange, ActiveTickAndLiquidityInRange>> =
            HashMap::new();

        let mut unresolved_ranges: HashMap<AmmPoolId, Vec<TickRange>> = HashMap::new();
        for (pool_id, ranges) in ranges_by_pool {
            for range in ranges {
                if let Some(liquidity) = self
                    .liquidities_by_ranges_cache
                    .get(&(pool_id, range.from, range.to))
                    .await
                {
                    resolved
                        .entry(pool_id)
                        .or_default()
                        .insert(range, liquidity);
                } else {
                    unresolved_ranges.entry(pool_id).or_default().push(range);
                }
            }
        }

        if unresolved_ranges.is_empty() {
            return Ok(resolved);
        }

        let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
        for (_, data_source) in self
            .data_sources
            .tick_enabled_dexes(self.chain_type, self.chain_id)
        {
            for (pool_id, ranges) in &unresolved_ranges {
                for range in ranges {
                    futures.push(
                        data_source
                            .fetch_active_tick_and_liquidity_in_range(
                                *pool_id, range.from, range.to,
                            )
                            .map_ok(|liquidity| (*pool_id, liquidity)),
                    );
                }
            }
        }

        while let Some(result) = futures.next().await {
            if let Ok((pool_id, active_tick_and_liquidity_in_range)) = result {
                self.active_ticks_cache
                    .insert(pool_id, active_tick_and_liquidity_in_range.active_tick)
                    .await;
                self.liquidities_by_ranges_cache
                    .insert(
                        (
                            pool_id,
                            active_tick_and_liquidity_in_range.liquidity_in_range.from,
                            active_tick_and_liquidity_in_range.liquidity_in_range.to,
                        ),
                        active_tick_and_liquidity_in_range,
                    )
                    .await;

                resolved.entry(pool_id).or_default().insert(
                    TickRange {
                        from: active_tick_and_liquidity_in_range.liquidity_in_range.from,
                        to: active_tick_and_liquidity_in_range.liquidity_in_range.to,
                    },
                    active_tick_and_liquidity_in_range,
                );
            }
        }

        Ok(resolved)
    }

    pub async fn resolve_active_ticks(
        &self,
        pools: HashSet<AmmPoolId>,
    ) -> Result<HashMap<AmmPoolId, ActiveTick>, ApiError> {
        if pools.is_empty() {
            return Ok(HashMap::new());
        }

        let mut resolved: HashMap<AmmPoolId, ActiveTick> = HashMap::new();

        let mut unresolved_pools: Vec<AmmPoolId> = vec![];
        for pool_id in pools {
            if let Some(active_tick) = self.active_ticks_cache.get(&pool_id).await {
                resolved.insert(pool_id, active_tick);
            } else {
                unresolved_pools.push(pool_id);
            }
        }

        if unresolved_pools.is_empty() {
            return Ok(resolved);
        }

        let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
        for (_, data_source) in self
            .data_sources
            .tick_enabled_dexes(self.chain_type, self.chain_id)
        {
            for pool_id in &unresolved_pools {
                futures.push(
                    data_source
                        .fetch_pool_active_tick(*pool_id)
                        .map_ok(|active_tick| (*pool_id, active_tick)),
                );
            }
        }

        while let Some(result) = futures.next().await {
            if let Ok((pool_id, active_tick)) = result {
                self.active_ticks_cache.insert(pool_id, active_tick).await;
                resolved.insert(pool_id, active_tick);
                break;
            } else if let Err(err) = result {
                tracing::warn!("Could not resolve active tick: {err:?}");
            }
        }

        Ok(resolved)
    }

    pub async fn resolve_ticks_in_ranges(
        &self,
        ranges_by_pool: HashMap<AmmPoolId, HashSet<TickRange>>,
    ) -> Result<HashMap<AmmPoolId, HashMap<TickRange, Vec<Tick>>>, ApiError> {
        if ranges_by_pool.is_empty() {
            return Ok(HashMap::new());
        }

        let mut resolved: HashMap<AmmPoolId, HashMap<TickRange, Vec<Tick>>> = HashMap::new();

        let mut unresolved_ranges: HashMap<AmmPoolId, Vec<TickRange>> = HashMap::new();
        for (pool_id, ranges) in ranges_by_pool {
            for range in ranges {
                if let Some(ticks) = self
                    .ticks_in_ranges_cache
                    .get(&(pool_id, range.from, range.to))
                    .await
                {
                    resolved.entry(pool_id).or_default().insert(range, ticks);
                } else {
                    unresolved_ranges.entry(pool_id).or_default().push(range);
                }
            }
        }

        if unresolved_ranges.is_empty() {
            return Ok(resolved);
        }

        let mut futures: FuturesUnordered<_> = FuturesUnordered::new();
        for (_, data_source) in self
            .data_sources
            .tick_enabled_dexes(self.chain_type, self.chain_id)
        {
            for (pool_id, ranges) in &unresolved_ranges {
                for range in ranges {
                    futures.push(
                        data_source
                            .fetch_pool_ticks_in_range(*pool_id, range.from, range.to)
                            .map_ok(|ticks| (*pool_id, range.from, range.to, ticks)),
                    );
                }
            }
        }

        while let Some(result) = futures.next().await {
            if let Ok((pool_id, lower_tick, upper_tick, ticks)) = result {
                self.ticks_in_ranges_cache
                    .insert((pool_id, lower_tick, upper_tick), ticks.clone())
                    .await;

                resolved.entry(pool_id).or_default().insert(
                    TickRange {
                        from: lower_tick,
                        to: upper_tick,
                    },
                    ticks,
                );
            }
        }

        Ok(resolved)
    }
}
