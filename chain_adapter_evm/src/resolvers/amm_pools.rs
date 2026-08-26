use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::{
    primitives::{Address, I256, U256},
    sol_types::SolCall,
};
use anyhow::Context;
use metrom_chain_adapter_commons::{
    ConcentratedLiquidityAmmPool, ConcentratedLiquidityAmmPoolToken,
};
use moka::future::Cache;

use crate::{
    resolvers::tokens::TokensResolver,
    types::{
        contracts::{
            ConcentratedLiquidityPool, Erc20,
            Multicall3::{self, Call3},
            Multicall3Client,
        },
        pools::ConcentratedAmmPoolCore,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

const UNCACHED_CALLS_PER_POOL: usize = 6;
const CACHED_CALLS_PER_POOL: usize = 5;

pub struct AmmPoolsResolver {
    chain_id: i32,
    db: Arc<Db>,
    tokens: Arc<TokensResolver>,
    multicall3: Arc<Multicall3Client>,
    cache: Cache<Address, ConcentratedLiquidityAmmPool>,
}

struct PoolState {
    fee: u32,
    tick: i32,
    sqrt_price_x96: U256,
    liquidity: U256,
}

struct ResolvedPool {
    address: Address,
    core: ConcentratedAmmPoolCore,
    state: PoolState,
    balances: Option<(U256, U256)>,
}

impl AmmPoolsResolver {
    pub fn new(
        chain_id: i32,
        db: Arc<Db>,
        tokens: Arc<TokensResolver>,
        multicall3: Arc<Multicall3Client>,
        cache_ttl: Duration,
    ) -> Self {
        Self {
            chain_id,
            db,
            tokens,
            multicall3,
            cache: Cache::builder().time_to_live(cache_ttl).build(),
        }
    }

    pub async fn resolve_concentrated(
        &self,
        addresses_to_resolve: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, ConcentratedLiquidityAmmPool>> {
        if addresses_to_resolve.is_empty() {
            return Ok(HashMap::new());
        }

        let mut resolved = HashMap::with_capacity(addresses_to_resolve.len());
        let mut addresses = HashSet::with_capacity(addresses_to_resolve.len());
        for address in addresses_to_resolve {
            match self.cache.get(&address).await {
                Some(pool) => {
                    resolved.insert(address, pool);
                }
                None => {
                    addresses.insert(address);
                }
            }
        }
        if addresses.is_empty() {
            return Ok(resolved);
        }

        let cached_cores = self
            .db
            .read_concentrated_amm_pools(self.chain_id, &addresses)
            .await
            .context("Could not read concentrated AMM pools from the database")?;

        let mut cached = vec![];
        let mut uncached = vec![];
        for address in addresses {
            match cached_cores.get(&address) {
                Some(core) => cached.push((address, *core)),
                None => uncached.push(address),
            }
        }

        let mut calls = Vec::with_capacity(
            cached.len() * CACHED_CALLS_PER_POOL + uncached.len() * UNCACHED_CALLS_PER_POOL,
        );
        for (address, core) in &cached {
            calls.push(pool_call(
                *address,
                ConcentratedLiquidityPool::feeCall::new(()).abi_encode(),
            ));
            calls.push(pool_call(
                *address,
                ConcentratedLiquidityPool::liquidityCall::new(()).abi_encode(),
            ));
            calls.push(pool_call(
                *address,
                ConcentratedLiquidityPool::slot0Call::new(()).abi_encode(),
            ));
            calls.push(pool_call(
                core.token_0,
                Erc20::balanceOfCall::new((*address,)).abi_encode(),
            ));
            calls.push(pool_call(
                core.token_1,
                Erc20::balanceOfCall::new((*address,)).abi_encode(),
            ));
        }
        for address in &uncached {
            calls.push(pool_call(
                *address,
                ConcentratedLiquidityPool::factoryCall::new(()).abi_encode(),
            ));
            calls.push(pool_call(
                *address,
                ConcentratedLiquidityPool::token0Call::new(()).abi_encode(),
            ));
            calls.push(pool_call(
                *address,
                ConcentratedLiquidityPool::token1Call::new(()).abi_encode(),
            ));
            calls.push(pool_call(
                *address,
                ConcentratedLiquidityPool::feeCall::new(()).abi_encode(),
            ));
            calls.push(pool_call(
                *address,
                ConcentratedLiquidityPool::liquidityCall::new(()).abi_encode(),
            ));
            calls.push(pool_call(
                *address,
                ConcentratedLiquidityPool::slot0Call::new(()).abi_encode(),
            ));
        }

        let calls_len = calls.len();
        let results = self
            .multicall3
            .aggregate3(calls)
            .call()
            .await
            .context("Could not multicall concentrated liquidity pool state")?;

        if results.len() != calls_len {
            anyhow::bail!(
                "Multicalled {calls_len} concentrated liquidity pool state calls, got {} results back",
                results.len()
            );
        }

        let (cached_results, uncached_results) =
            results.split_at(cached.len() * CACHED_CALLS_PER_POOL);

        let mut pools = vec![];
        for ((address, core), result) in cached
            .into_iter()
            .zip(cached_results.chunks(CACHED_CALLS_PER_POOL))
        {
            let state = match resolve_pool_state(&result[0], &result[1], &result[2]) {
                Ok(state) => state,
                Err(err) => {
                    tracing::warn!(
                        "Could not read state of cached pool {address} on chain {}, skipping: {err:?}",
                        self.chain_id
                    );
                    continue;
                }
            };

            let balances = match resolve_balances(&result[3], &result[4]) {
                Ok(balances) => balances,
                Err(err) => {
                    tracing::warn!(
                        "Could not read reserves of cached pool {address} on chain {}, skipping: {err:?}",
                        self.chain_id
                    );
                    continue;
                }
            };

            pools.push(ResolvedPool {
                address,
                core,
                state,
                balances: Some(balances),
            });
        }

        let mut newly_resolved_cores = HashMap::new();
        for (address, result) in uncached
            .into_iter()
            .zip(uncached_results.chunks(UNCACHED_CALLS_PER_POOL))
        {
            let core = match resolve_pool_core(result) {
                Ok(core) => core,
                Err(err) => {
                    tracing::debug!(
                        "Address {address} on chain {} is not a concentrated liquidity pool, skipping: {err:?}",
                        self.chain_id
                    );
                    continue;
                }
            };

            let state = match resolve_pool_state(&result[3], &result[4], &result[5]) {
                Ok(state) => state,
                Err(err) => {
                    tracing::debug!(
                        "Address {address} on chain {} is not a concentrated liquidity pool, skipping: {err:?}",
                        self.chain_id
                    );
                    continue;
                }
            };

            newly_resolved_cores.insert(address, core);
            pools.push(ResolvedPool {
                address,
                core,
                state,
                balances: None,
            });
        }

        if pools.is_empty() {
            return Ok(resolved);
        }

        let token_addresses: HashSet<Address> = pools
            .iter()
            .flat_map(|pool| [pool.core.token_0, pool.core.token_1])
            .collect();

        // The reserves of a pool discovered in this very call could not be
        // asked for before its tokens were known, so they take a second round;
        // the token metadata resolution is independent and runs alongside it.
        let (balances, tokens) = tokio::try_join!(
            self.resolve_missing_balances(&pools),
            self.tokens.resolve(token_addresses)
        )?;

        if !newly_resolved_cores.is_empty()
            && let Err(err) = self
                .db
                .write_concentrated_amm_pools(self.chain_id, newly_resolved_cores)
                .await
        {
            tracing::error!(
                "Could not cache resolved concentrated AMM pools on chain {}: {err:?}",
                self.chain_id
            );
        }

        for pool in pools {
            let (token_0_balance, token_1_balance) = match pool
                .balances
                .or_else(|| balances.get(&pool.address).copied())
            {
                Some(balances) => balances,
                None => continue,
            };

            let Some(token_0) = tokens.get(&pool.core.token_0) else {
                tracing::warn!(
                    "No metadata for token {} of pool {} on chain {}; pool skipped",
                    pool.core.token_0,
                    pool.address,
                    self.chain_id
                );
                continue;
            };
            let Some(token_1) = tokens.get(&pool.core.token_1) else {
                tracing::warn!(
                    "No metadata for token {} of pool {} on chain {}; pool skipped",
                    pool.core.token_1,
                    pool.address,
                    self.chain_id
                );
                continue;
            };

            let resolved_pool = ConcentratedLiquidityAmmPool {
                factory: pool.core.factory.into(),
                token_0: ConcentratedLiquidityAmmPoolToken {
                    address: pool.core.token_0.into(),
                    decimals: token_0.decimals,
                    symbol: token_0.symbol.clone(),
                    name: token_0.name.clone(),
                    balance: token_0_balance,
                },
                token_1: ConcentratedLiquidityAmmPoolToken {
                    address: pool.core.token_1.into(),
                    decimals: token_1.decimals,
                    symbol: token_1.symbol.clone(),
                    name: token_1.name.clone(),
                    balance: token_1_balance,
                },
                fee: pool.state.fee,
                tick: pool.state.tick,
                sqrt_price_x96: pool.state.sqrt_price_x96,
                liquidity: pool.state.liquidity,
            };

            self.cache.insert(pool.address, resolved_pool.clone()).await;
            resolved.insert(pool.address, resolved_pool);
        }

        Ok(resolved)
    }

    async fn resolve_missing_balances(
        &self,
        pools: &[ResolvedPool],
    ) -> anyhow::Result<HashMap<Address, (U256, U256)>> {
        let pending: Vec<&ResolvedPool> = pools
            .iter()
            .filter(|pool| pool.balances.is_none())
            .collect();
        if pending.is_empty() {
            return Ok(HashMap::new());
        }

        let mut calls = Vec::with_capacity(pending.len() * 2);
        for pool in &pending {
            calls.push(pool_call(
                pool.core.token_0,
                Erc20::balanceOfCall::new((pool.address,)).abi_encode(),
            ));
            calls.push(pool_call(
                pool.core.token_1,
                Erc20::balanceOfCall::new((pool.address,)).abi_encode(),
            ));
        }

        let results = self
            .multicall3
            .aggregate3(calls)
            .call()
            .await
            .context("Could not multicall concentrated liquidity pool reserves")?;

        let mut resolved = HashMap::with_capacity(pending.len());
        for (pool, result) in pending.into_iter().zip(results.chunks(2)) {
            match resolve_balances(&result[0], &result[1]) {
                Ok(balances) => {
                    resolved.insert(pool.address, balances);
                }
                Err(err) => tracing::warn!(
                    "Could not read reserves of pool {} on chain {}, skipping: {err:?}",
                    pool.address,
                    self.chain_id
                ),
            }
        }

        Ok(resolved)
    }
}

fn pool_call(target: Address, call_data: Vec<u8>) -> Call3 {
    Call3 {
        target,
        callData: call_data.into(),
        allowFailure: true,
    }
}

fn resolve_pool_core(results: &[Multicall3::Result]) -> anyhow::Result<ConcentratedAmmPoolCore> {
    Ok(ConcentratedAmmPoolCore {
        factory: decode_address(&results[0])?,
        token_0: decode_address(&results[1])?,
        token_1: decode_address(&results[2])?,
    })
}

fn resolve_pool_state(
    fee: &Multicall3::Result,
    liquidity: &Multicall3::Result,
    slot0: &Multicall3::Result,
) -> anyhow::Result<PoolState> {
    let (sqrt_price_x96, tick) = decode_slot0(slot0)?;
    Ok(PoolState {
        fee: decode_uint(fee)?.try_into()?,
        liquidity: decode_uint(liquidity)?,
        sqrt_price_x96,
        tick,
    })
}

fn resolve_balances(
    token_0: &Multicall3::Result,
    token_1: &Multicall3::Result,
) -> anyhow::Result<(U256, U256)> {
    Ok((
        decode_uint(token_0).context("Could not decode the token 0 reserve")?,
        decode_uint(token_1).context("Could not decode the token 1 reserve")?,
    ))
}

fn successful_data(result: &Multicall3::Result) -> anyhow::Result<&[u8]> {
    if !result.success {
        anyhow::bail!("The call failed");
    }
    Ok(result.returnData.as_ref())
}

fn decode_address(result: &Multicall3::Result) -> anyhow::Result<Address> {
    let data = successful_data(result)?;
    if data.len() < 32 {
        anyhow::bail!(
            "Expected at least 32 bytes of return data, got {}",
            data.len()
        );
    }
    Ok(Address::from_slice(&data[12..32]))
}

fn decode_uint(result: &Multicall3::Result) -> anyhow::Result<U256> {
    let data = successful_data(result)?;
    if data.len() < 32 {
        anyhow::bail!(
            "Expected at least 32 bytes of return data, got {}",
            data.len()
        );
    }
    Ok(U256::from_be_slice(&data[0..32]))
}

/// `slot0` leads with `(uint160 sqrtPriceX96, int24 tick)` across every
/// implementation we care about; whatever follows differs and is ignored.
fn decode_slot0(result: &Multicall3::Result) -> anyhow::Result<(U256, i32)> {
    let data = successful_data(result)?;
    if data.len() < 64 {
        anyhow::bail!(
            "Expected at least 64 bytes of return data, got {}",
            data.len()
        );
    }

    let sqrt_price_x96 = U256::from_be_slice(&data[0..32]);
    let tick: [u8; 32] = data[32..64].try_into()?;
    let tick = i32::try_from(I256::from_be_bytes(tick))?;

    Ok((sqrt_price_x96, tick))
}
