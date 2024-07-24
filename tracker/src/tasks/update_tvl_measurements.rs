use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, OnceLock},
};

use chrono::NaiveDateTime;
use futures::{stream::FuturesUnordered, StreamExt};
use metrom_commons::{
    clients::{
        defillama::{DefiLlamaClient, FetchPricesError},
        subgraph::SubgraphQueryError,
    },
    traits::{Pow, ToPrimitive},
    types::{Address, BigDecimal, BigUint},
};
use thiserror::Error;

use crate::{
    commons::{BaseTokens, InsertableTvlMeasurement},
    db::{Db, WriteDbError},
    subgraph::{AmmSubgraphClient, Pool, Token},
};

fn bd_10() -> BigDecimal {
    static VALUE: OnceLock<BigDecimal> = OnceLock::new();
    VALUE
        .get_or_init(|| "10".parse::<BigDecimal>().unwrap())
        .clone()
}

pub struct UpdateTvlMeasurementsParams {
    pub db: Db,
    pub base_tokens: HashMap<BigUint, BaseTokens>,
    pub amm_subgraph_clients: Vec<AmmSubgraphClient>,
    pub defillama_client: DefiLlamaClient,
}

#[derive(Error, Debug)]
pub enum UpdateTvlMeasurementsError {
    #[error("Could not fetch pools by chain")]
    FetchPoolsByChain(#[source] SubgraphQueryError),
    #[error("Could not fetch base token USD prices")]
    FetchBaseTokenUsdPrices(#[source] FetchPricesError),
    #[error("Could not resolve token")]
    ResolveTokenPrices(#[source] UpdateTokenPriceError),
    #[error("Could not update TVL measurements in the database")]
    Db(#[source] WriteDbError),
}

pub async fn update_tvl_measurements(
    execution_time: NaiveDateTime,
    params: Arc<UpdateTvlMeasurementsParams>,
) -> Result<(), UpdateTvlMeasurementsError> {
    tracing::info!("Updating TVL measurements");

    tracing::info!("Fetching pools by chain");
    let (pools_fetched, pools_by_chain) = fetch_pools_by_chain(&params.amm_subgraph_clients)
        .await
        .map_err(UpdateTvlMeasurementsError::FetchPoolsByChain)?;
    tracing::info!("{pools_fetched} pools fetched from AMM subgraphs across all chains");

    tracing::info!("Fetching base token prices");
    let base_token_usd_prices =
        fetch_base_token_usd_prices(&params.base_tokens, &params.defillama_client)
            .await
            .map_err(UpdateTvlMeasurementsError::FetchBaseTokenUsdPrices)?;
    tracing::info!("Base token prices fetched");

    tracing::info!("Resolving token prices");
    let mut prices = resolve_token_prices(&pools_by_chain, base_token_usd_prices)
        .map_err(UpdateTvlMeasurementsError::ResolveTokenPrices)?;
    tracing::info!(
        "{} Token prices resolved",
        prices.values().fold(0, |accumulator, chain_prices| {
            accumulator + chain_prices.len()
        })
    );

    tracing::info!("Measuring TVLs");
    let mut measurements = vec![];
    for (chain_id, pools) in pools_by_chain.into_iter() {
        for pool in pools.into_iter() {
            let chain_prices = prices.entry(chain_id.clone()).or_default();

            let token0_usd_price = chain_prices.get(&pool.token0.address).cloned();
            let token1_usd_price = chain_prices.get(&pool.token0.address).cloned();

            if token0_usd_price.is_none() && token1_usd_price.is_none() {
                // a price could not be determined for both tokens in the pair, skip
                continue;
            }

            let token0_tvl = match resolve_tvl(pool.token0.tvl, pool.token0.decimals) {
                Ok(tvl) => tvl,
                Err(err) => {
                    tracing::error!("Could not resolve token 0 TVL: {err:?}");
                    continue;
                }
            };
            let token1_tvl = match resolve_tvl(pool.token1.tvl, pool.token1.decimals) {
                Ok(tvl) => tvl,
                Err(err) => {
                    tracing::error!("Could not resolve token 1 TVL: {err:?}");
                    continue;
                }
            };

            let tvl = ((token0_usd_price.unwrap() * token0_tvl)
                + (token1_usd_price.unwrap() * token1_tvl))
                .with_scale(4);
            measurements.push(InsertableTvlMeasurement {
                chain_id: chain_id.clone(),
                pool_address: pool.address,
                created_at: execution_time,
                tvl,
            });
        }
    }

    let measurements_len = measurements.len();
    if measurements_len > 0 {
        tracing::info!("Inserting {measurements_len} new measurements into the database");
    }

    params
        .db
        .advance_tvl_measurements(execution_time, measurements)
        .await
        .map_err(UpdateTvlMeasurementsError::Db)?;

    Ok(())
}

async fn fetch_pools_by_chain(
    amm_subgraph_clients: &[AmmSubgraphClient],
) -> Result<(usize, HashMap<BigUint, Vec<Pool>>), SubgraphQueryError> {
    let mut futures = amm_subgraph_clients
        .iter()
        .map(|client| client.fetch_pools())
        .collect::<FuturesUnordered<_>>();

    let mut pools_fetched = 0;
    let mut pools_by_chain = HashMap::new();
    while let Some(res) = futures.next().await {
        let (chain_id, pools) = res?;
        pools_fetched += pools.len();
        pools_by_chain.insert(chain_id, pools);
    }

    Ok((pools_fetched, pools_by_chain))
}

async fn fetch_base_token_usd_prices(
    base_tokens: &HashMap<BigUint, BaseTokens>,
    defillama_client: &DefiLlamaClient,
) -> Result<HashMap<BigUint, HashMap<Address, BigDecimal>>, FetchPricesError> {
    let ids = base_tokens
        .values()
        .flat_map(|chain_base_tokens| chain_base_tokens.keys().cloned())
        .collect::<HashSet<String>>();

    let fetched = defillama_client.fetch_prices(ids).await?;

    let mut prices: HashMap<BigUint, HashMap<Address, BigDecimal>> = HashMap::new();
    for (chain_id, base_tokens) in base_tokens.iter() {
        let chain_prices = prices.entry(chain_id.clone()).or_default();
        for (id, address) in base_tokens.iter() {
            if let Some(price) = fetched.get(id) {
                chain_prices.insert(*address, price.clone());
            } else {
                tracing::error!(
                    "Could not fetch price for base token {} in chain {}",
                    address,
                    chain_id
                );
            }
        }
    }

    Ok(prices)
}

#[derive(Debug)]
struct TemporaryTokenPrice {
    price: BigDecimal,
    liquidity: f64,
}

fn resolve_token_prices(
    pools_by_chain: &HashMap<BigUint, Vec<Pool>>,
    base_token_usd_prices_by_chain: HashMap<BigUint, HashMap<Address, BigDecimal>>,
) -> Result<HashMap<BigUint, HashMap<Address, BigDecimal>>, UpdateTokenPriceError> {
    let mut prices: HashMap<BigUint, HashMap<Address, TemporaryTokenPrice>> = HashMap::new();

    // we start by finding the prices of those tokens that are directly paired
    // with base tokens, and then we use these prices to potentially resolve prices
    // for pairs with no base tokens in them
    let mut unpriced_pools = vec![];
    for (chain_id, pools) in pools_by_chain.iter() {
        if let Some(base_token_usd_prices) = base_token_usd_prices_by_chain.get(chain_id) {
            let prices = prices.entry(chain_id.clone()).or_default();
            for pool in pools.iter() {
                let token0_usd_price = base_token_usd_prices.get(&pool.token0.address);
                let token1_usd_price = base_token_usd_prices.get(&pool.token1.address);

                if token0_usd_price.is_some() && token1_usd_price.is_some() {
                    // this loop has to find the price for those tokens that are paired with
                    // base tokens, but if both tokens in a pair are base tokens, we just do
                    // nothing as they are both already priced
                    continue;
                } else if let Some(token0_usd_price) = token0_usd_price {
                    update_token_price(
                        prices,
                        token0_usd_price.clone(),
                        &pool.token0,
                        &pool.token1,
                    )?;
                } else if let Some(token1_usd_price) = token1_usd_price {
                    update_token_price(
                        prices,
                        token1_usd_price.clone(),
                        &pool.token1,
                        &pool.token0,
                    )?;
                } else {
                    unpriced_pools.push((chain_id.clone(), pool));
                }
            }
        }
    }

    // add base token prices to prices map
    for (chain_id, base_token_usd_prices) in base_token_usd_prices_by_chain.into_iter() {
        let chain_usd_prices = prices.entry(chain_id.clone()).or_default();
        for (address, price) in base_token_usd_prices.into_iter() {
            chain_usd_prices.insert(
                address,
                TemporaryTokenPrice {
                    price,
                    liquidity: f64::INFINITY,
                },
            );
        }
    }

    // resolve any potentially unresolved token price
    for (chain_id, pool) in unpriced_pools.into_iter() {
        let prices = prices.entry(chain_id).or_default();
        if let Some(token0_usd_price) = prices.get(&pool.token0.address) {
            update_token_price(
                prices,
                token0_usd_price.price.clone(),
                &pool.token0,
                &pool.token1,
            )?;
        } else if let Some(token1_usd_price) = prices.get(&pool.token1.address) {
            update_token_price(
                prices,
                token1_usd_price.price.clone(),
                &pool.token1,
                &pool.token0,
            )?;
        }
    }

    Ok(prices
        .into_iter()
        .map(|(chain, prices)| {
            (
                chain,
                prices
                    .into_iter()
                    .map(|(address, tmp_price)| (address, tmp_price.price))
                    .collect(),
            )
        })
        .collect())
}

// TODO: make this specifiable through config
const MIN_BASE_TOKEN_LIQUIDITY_USD: f64 = 10f64;

#[derive(Error, Debug)]
pub enum UpdateTokenPriceError {
    #[error("Could not resolve TVL")]
    ResolveTvl(#[source] ResolveTvlError),
    #[error("Could not convert USD liquidity {0} to f64")]
    ConvertLiquidity(BigDecimal),
}

fn update_token_price(
    prices: &mut HashMap<Address, TemporaryTokenPrice>,
    base_token_usd_price: BigDecimal,
    base_token: &Token,
    quote_token: &Token,
) -> Result<(), UpdateTokenPriceError> {
    let base_token_tvl = resolve_tvl(base_token.tvl.clone(), base_token.decimals.clone())
        .map_err(UpdateTokenPriceError::ResolveTvl)?;
    let base_token_liquidity = base_token_tvl.clone() * base_token_usd_price.clone();
    let base_token_liquidity =
        base_token_liquidity
            .clone()
            .to_f64()
            .ok_or(UpdateTokenPriceError::ConvertLiquidity(
                base_token_liquidity,
            ))?;

    if base_token_liquidity >= MIN_BASE_TOKEN_LIQUIDITY_USD {
        let quote_token_price = prices
            .entry(quote_token.address)
            .or_insert(TemporaryTokenPrice {
                price: BigDecimal::zero(),
                liquidity: 0f64,
            });
        if base_token_liquidity > quote_token_price.liquidity {
            quote_token_price.liquidity = base_token_liquidity;
            quote_token_price.price = base_token_usd_price * quote_token.price.clone();
        }
    }
    Ok(())
}

#[derive(Error, Debug)]
pub enum ResolveTvlError {
    #[error("Could not convert decimals {0} to u32")]
    ConvertDecimals(BigUint),
}

fn resolve_tvl(tvl: BigUint, decimals: BigUint) -> Result<BigDecimal, ResolveTvlError> {
    let tvl: BigDecimal = tvl.into();
    let decimals = decimals
        .clone()
        .to_u32()
        .ok_or(ResolveTvlError::ConvertDecimals(decimals))?;
    Ok(tvl / bd_10().pow(decimals))
}
