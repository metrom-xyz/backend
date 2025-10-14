use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::U256;
use anyhow::Context;
use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::types::{address::Address, amm_pool_id::AmmPoolId, chain_type::ChainType};
use metrom_data_sources::{
    registry::DataSourcesRegistry,
    traits::amm::ticks::{ActiveTick, ActiveTickAndLiquidityInRange, Tick},
};
use metrom_resolver_commons::{AmmPool, TokenWithAddress};
use moka::future::Cache;

use crate::{
    db::Db,
    resolvers::{
        coingecko::CoingeckoResolver, prices::PricesResolver, utils::resolve_priceable_pools_tvl,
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
        coingecko_resolver: &CoingeckoResolver,
        prices_resolver: &PricesResolver,
        with_tvl: bool,
        with_liquidity: bool,
    ) -> anyhow::Result<HashMap<AmmPoolId, AmmPool>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }

        let mut resolved = self
            .db
            .read_amm_pools(self.chain_type, self.chain_id, &ids)
            .await
            .context("Could not read AMM pools from the database")?;

        let mut unresolved_ids = vec![];
        for id in ids.into_iter() {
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

        let mut priceable_futures: FuturesUnordered<_> = self
            .data_sources
            .priceable_dexes(self.chain_type, self.chain_id)
            .map(|(_, data_source)| {
                data_source.fetch_priceable_pools_by_ids(unresolved_ids.clone())
            })
            .collect();
        let mut base_token_futures: FuturesUnordered<_> = self
            .data_sources
            .base_token_dexes(self.chain_type, self.chain_id)
            .map(|(_, data_source)| {
                data_source.fetch_priceable_pools_by_ids(
                    &self.base_token_addresses,
                    unresolved_ids.clone(),
                )
            })
            .collect();

        let mut priceable_pools = HashMap::new();
        while let Some(result) = priceable_futures.next().await {
            priceable_pools.extend(
                result
                    .with_context(|| {
                        format!(
                            "Could not fetch priceable pools from data source on chain with id {}",
                            self.chain_id
                        )
                    })?
                    .into_iter(),
            );
        }

        let mut base_token_pools = HashMap::new();
        while let Some(result) = base_token_futures.next().await {
            base_token_pools.extend(
                result
                    .with_context(|| {
                        format!(
                            "Could not fetch base token pools from data source on chain with id {}",
                            self.chain_id
                        )
                    })?
                    .into_iter(),
            );
        }

        let mut resolved_usd_tvls = if with_tvl {
            let base_token_usd_prices = prices_resolver
                .resolve_base_token_usd_prices(coingecko_resolver)
                .await
                .with_context(|| {
                    format!(
                        "Could not resolve prices on chain with id {}",
                        self.chain_id
                    )
                })?;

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
        for (id, pool) in priceable_pools.into_iter() {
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
        for (id, pool) in base_token_pools.into_iter() {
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
        coingecko_resolver: &CoingeckoResolver,
        prices_resolver: &PricesResolver,
    ) -> anyhow::Result<HashMap<AmmPoolId, AmmPool>> {
        if let Some(cached) = self.all_pools_with_tvl_cache.get(&dex).await {
            return Ok(cached.clone());
        }

        let base_token_usd_prices = prices_resolver
            .resolve_base_token_usd_prices(coingecko_resolver)
            .await
            .context("Could not resolve base token USD prices")?;

        let base_token_addresses: Vec<Address> = base_token_usd_prices.keys().copied().collect();
        let mut futures: FuturesUnordered<_> = self
            .data_sources
            .priceable_dexes(self.chain_type, self.chain_id)
            .filter(|(data_source_dex, data_source)| {
                data_source.supports_get_all_pools_with_tvl() && **data_source_dex == dex.clone()
            })
            .map(|(_, data_source)| {
                data_source.fetch_priceable_pools_containing_tokens(base_token_addresses.clone())
            })
            .collect();

        if futures.is_empty() {
            anyhow::bail!("Unsupported dex {dex}");
        }

        let mut pools = HashMap::new();
        while let Some(result) = futures.next().await {
            pools.extend(
                result
                    .with_context(|| {
                        format!(
                            "Could not fetch pools from data source on chain with id {}",
                            self.chain_id
                        )
                    })?
                    .into_iter(),
            );
        }

        let usd_tvls = resolve_priceable_pools_tvl(
            &pools,
            &HashMap::new(),
            Some(self.minimum_base_token_usd_liquidity),
            &base_token_usd_prices,
        );

        let mut resolved = HashMap::new();
        for (_, pool) in pools.into_iter() {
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
                            })
                            .collect(),
                        fee: pool.fee,
                        usd_tvl: Some(usd_tvl),
                        liquidity: Some(pool.liquidity),
                    },
                );
            }
        }

        self.all_pools_with_tvl_cache
            .insert(dex.clone(), resolved.clone())
            .await;

        Ok(resolved)
    }

    // TODO: this is only partially right... to do this properly, we should also fetch the currently
    // active pool's tick and check if the fetched position's are currently active, and filter out
    //inactive positions. When this is implemented the name of the function should change too
    pub async fn resolve_liquidities_by_addresses(
        &self,
        addresses_by_pool: HashMap<AmmPoolId, HashSet<Address>>,
    ) -> anyhow::Result<HashMap<AmmPoolId, HashMap<Address, U256>>> {
        if addresses_by_pool.is_empty() {
            return Ok(HashMap::new());
        }

        let mut resolved: HashMap<AmmPoolId, HashMap<Address, U256>> = HashMap::new();

        let mut unresolved_addresses: HashMap<AmmPoolId, Vec<Address>> = HashMap::new();
        for (pool_id, addresses) in addresses_by_pool.into_iter() {
            for address in addresses.into_iter() {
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

        let mut resolved = HashMap::new();
        while let Some(result) = futures.next().await {
            let (pool_id, liquidities_by_owner) = result.with_context(|| {
                format!(
                    "Could not fetch liquidities by owners from data source on chain with id {}",
                    self.chain_id
                )
            })?;

            for (address, liquidity) in &liquidities_by_owner {
                self.liquidities_by_addresses_cache
                    .insert((pool_id, *address), *liquidity)
                    .await;
            }

            resolved.insert(pool_id, liquidities_by_owner);
        }

        Ok(resolved)
    }

    pub async fn resolve_active_ticks_and_liquidities_in_ranges(
        &self,
        ranges_by_pool: HashMap<AmmPoolId, HashSet<(i32, i32)>>,
    ) -> anyhow::Result<HashMap<AmmPoolId, HashMap<(i32, i32), ActiveTickAndLiquidityInRange>>>
    {
        if ranges_by_pool.is_empty() {
            return Ok(HashMap::new());
        }

        let mut resolved: HashMap<AmmPoolId, HashMap<(i32, i32), ActiveTickAndLiquidityInRange>> =
            HashMap::new();

        let mut unresolved_ranges: HashMap<AmmPoolId, Vec<(i32, i32)>> = HashMap::new();
        for (pool_id, ranges) in ranges_by_pool.into_iter() {
            for range in ranges {
                if let Some(liquidity) = self
                    .liquidities_by_ranges_cache
                    .get(&(pool_id, range.0, range.1))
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
                for (lower_tick, upper_tick) in ranges {
                    futures.push(
                        data_source
                            .fetch_active_tick_and_liquidity_in_range(
                                *pool_id,
                                *lower_tick,
                                *upper_tick,
                            )
                            .map_ok(|liquidity| (*pool_id, liquidity)),
                    );
                }
            }
        }

        while let Some(result) = futures.next().await {
            let (pool_id, active_tick_and_liquidity_in_range) = result.with_context(|| {
                format!(
                    "Could not fetch liquidities by ranges from data source on chain with id {}",
                    self.chain_id
                )
            })?;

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
                (
                    active_tick_and_liquidity_in_range.liquidity_in_range.from,
                    active_tick_and_liquidity_in_range.liquidity_in_range.to,
                ),
                active_tick_and_liquidity_in_range,
            );
        }

        Ok(resolved)
    }

    pub async fn resolve_active_ticks(
        &self,
        pools: HashSet<AmmPoolId>,
    ) -> anyhow::Result<HashMap<AmmPoolId, ActiveTick>> {
        if pools.is_empty() {
            return Ok(HashMap::new());
        }

        let mut resolved: HashMap<AmmPoolId, ActiveTick> = HashMap::new();

        let mut unresolved_pools: Vec<AmmPoolId> = vec![];
        for pool_id in pools.into_iter() {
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
            let (pool_id, active_tick) = result.with_context(|| {
                format!(
                    "Could not fetch active tick from data source on chain with id {}",
                    self.chain_id
                )
            })?;

            self.active_ticks_cache.insert(pool_id, active_tick).await;
            resolved.insert(pool_id, active_tick);
        }

        Ok(resolved)
    }

    pub async fn resolve_ticks_in_ranges(
        &self,
        ranges_by_pool: HashMap<AmmPoolId, HashSet<(i32, i32)>>,
    ) -> anyhow::Result<HashMap<AmmPoolId, HashMap<(i32, i32), Vec<Tick>>>> {
        if ranges_by_pool.is_empty() {
            return Ok(HashMap::new());
        }

        let mut resolved: HashMap<AmmPoolId, HashMap<(i32, i32), Vec<Tick>>> = HashMap::new();

        let mut unresolved_ranges: HashMap<AmmPoolId, Vec<(i32, i32)>> = HashMap::new();
        for (pool_id, ranges) in ranges_by_pool.into_iter() {
            for range in ranges {
                if let Some(ticks) = self
                    .ticks_in_ranges_cache
                    .get(&(pool_id, range.0, range.1))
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
                for (lower_tick, upper_tick) in ranges {
                    futures.push(
                        data_source
                            .fetch_pool_ticks_in_range(*pool_id, *lower_tick, *upper_tick)
                            .map_ok(|ticks| (*pool_id, *lower_tick, *upper_tick, ticks)),
                    );
                }
            }
        }

        while let Some(result) = futures.next().await {
            let (pool_id, lower_tick, upper_tick, ticks) = result.with_context(|| {
                format!(
                    "Could not fetch ticks in ranges from data source on chain with id {}",
                    self.chain_id
                )
            })?;

            self.ticks_in_ranges_cache
                .insert((pool_id, lower_tick, upper_tick), ticks.clone())
                .await;
            resolved
                .entry(pool_id)
                .or_default()
                .insert((lower_tick, upper_tick), ticks);
        }

        Ok(resolved)
    }
}
