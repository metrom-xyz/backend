use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, LazyLock},
};

use metrom_commons::{
    clients::defillama::{DefiLlamaClient, FetchPricesError},
    traits::{ToPrimitive, Zero},
    types::{
        Address, BigDecimal, BigUint, LightBlock, TokenPriceMeasurement, TvlMeasurement, BD_0,
    },
};
use thiserror::Error;

use crate::{
    commons::{BaseTokens, SubgraphFetchedPool, SubgraphFetchedToken},
    db::{Db, WriteDbError},
};

const PRICES_SCALE: i64 = 4;

pub static BD_2: LazyLock<BigDecimal> = LazyLock::new(|| "2".parse::<BigDecimal>().unwrap());

#[derive(Error, Debug)]
pub enum UpdateTokenPricesAndTvlMeasurementsError {
    #[error("Could not fetch base token USD prices")]
    FetchBaseTokenUsdPrices(#[source] FetchPricesError),
    #[error("Could not resolve token")]
    ResolveTokenPrices(#[source] UpdateTokenPriceError),
    #[error("Could not convert {0} to f64")]
    ConvertTvl(BigDecimal),
    #[error("Could not convert {0} to f64")]
    ConvertPrice(BigDecimal),
    #[error("Could not update TVL measurements in the database")]
    Db(#[source] WriteDbError),
}

#[allow(clippy::too_many_arguments)]
pub async fn update_token_prices_and_tvl_measurements(
    chain_id: BigUint,
    min_base_token_liquidity_usd: f64,
    max_measurements_range_seconds: i32,
    latest_valid_block: LightBlock,
    pools: Vec<SubgraphFetchedPool>,
    db: Db,
    base_tokens: Arc<BaseTokens>,
    defillama_client: DefiLlamaClient,
) -> Result<(), UpdateTokenPricesAndTvlMeasurementsError> {
    tracing::info!("Updating TVL measurements");

    tracing::info!("Fetching base token prices");
    let base_token_usd_prices = fetch_base_token_usd_prices(&base_tokens, &defillama_client)
        .await
        .map_err(UpdateTokenPricesAndTvlMeasurementsError::FetchBaseTokenUsdPrices)?;
    tracing::info!("Base token prices fetched");

    tracing::info!("Resolving token prices");
    let token_prices =
        resolve_token_prices(min_base_token_liquidity_usd, &pools, &base_token_usd_prices)
            .map_err(UpdateTokenPricesAndTvlMeasurementsError::ResolveTokenPrices)?;
    tracing::info!("{} token prices resolved", token_prices.len());

    tracing::info!("Measuring TVLs");
    let mut tvl_measurements = vec![];
    for pool in pools.into_iter() {
        let token0_usd_price = base_token_usd_prices.get(&pool.token0.address).cloned();
        let token1_usd_price = base_token_usd_prices.get(&pool.token1.address).cloned();

        let tvl = match (token0_usd_price, token1_usd_price) {
            (None, None) => {
                // a price could not be determined for both tokens in the pool, skip
                continue;
            }
            (Some(token0_usd_price), Some(token1_usd_price)) => {
                // both tokens in the pool are base tokens: sum the usd amounts
                (pool.token0.tvl * token0_usd_price) + (pool.token1.tvl * token1_usd_price)
            }
            (Some(token0_usd_price), None) => {
                // in this case only the token 0 is a base token: calculate its usd
                // value and duplicate it
                (pool.token0.tvl * token0_usd_price) * BD_2.clone()
            }
            (None, Some(token1_usd_price)) => {
                // in this case only the token 1 is a base token: calculate its usd
                // value and duplicate it
                (pool.token1.tvl * token1_usd_price) * BD_2.clone()
            }
        };
        let tvl = tvl
            .clone()
            .to_f64()
            .ok_or(UpdateTokenPricesAndTvlMeasurementsError::ConvertTvl(tvl))?;

        if !tvl.is_zero() {
            tvl_measurements.push(TvlMeasurement {
                chain_id: chain_id.clone(),
                pool_address: pool.address,
                block_number: latest_valid_block.number.clone(),
                block_timestamp: latest_valid_block.timestamp,
                tvl,
            });
        }
    }
    tracing::info!("{} TVL measurements done", tvl_measurements.len());

    let mut token_price_measurements = vec![];
    for (token_address, price) in token_prices.into_iter() {
        if !price.is_zero() {
            let price = price.clone().to_f64().ok_or(
                UpdateTokenPricesAndTvlMeasurementsError::ConvertPrice(price),
            )?;
            token_price_measurements.push(TokenPriceMeasurement {
                chain_id: chain_id.clone(),
                token_address,
                block_number: latest_valid_block.number.clone(),
                block_timestamp: latest_valid_block.timestamp,
                price,
            });
        }
    }
    tracing::info!(
        "{} token price measurements done",
        token_price_measurements.len()
    );

    db.advance_token_prices_and_tvl_measurements(
        &chain_id,
        max_measurements_range_seconds,
        token_price_measurements,
        tvl_measurements,
    )
    .await
    .map_err(UpdateTokenPricesAndTvlMeasurementsError::Db)?;

    Ok(())
}

async fn fetch_base_token_usd_prices(
    base_tokens: &BaseTokens,
    defillama_client: &DefiLlamaClient,
) -> Result<HashMap<Address, BigDecimal>, FetchPricesError> {
    let ids = base_tokens.keys().cloned().collect::<HashSet<String>>();

    let fetched = defillama_client.fetch_prices(ids).await?;

    let mut prices = HashMap::new();
    for (id, base_token) in base_tokens.iter() {
        if let Some(price) = fetched.get(id) {
            prices.insert(base_token.address, price.clone().with_scale(PRICES_SCALE));
        } else {
            tracing::error!(
                "Could not fetch price for base token {}",
                base_token.address
            );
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
    min_base_token_liquidity_usd: f64,
    pools: &[SubgraphFetchedPool],
    base_token_usd_prices: &HashMap<Address, BigDecimal>,
) -> Result<HashMap<Address, BigDecimal>, UpdateTokenPriceError> {
    let mut prices: HashMap<Address, TemporaryTokenPrice> = HashMap::new();

    // here we try to find the prices of those tokens that are directly paired
    // with base tokens. If a pool has no base token in it, we ignore it (double check,
    // since pools without base tokens should have been already filtered out in the
    // subgraph query)
    for pool in pools.iter() {
        let token0_usd_price = base_token_usd_prices.get(&pool.token0.address);
        let token1_usd_price = base_token_usd_prices.get(&pool.token1.address);

        if (token0_usd_price.is_some() && token1_usd_price.is_some())
            || (token0_usd_price.is_none() && token1_usd_price.is_none())
        {
            // the second case in the if condition should never happen unless an error
            // happens fetching a base token prices, as only pairs with at least a base
            // token in the pool are considered and fetched from the subgraph
            continue;
        } else if let Some(token0_usd_price) = token0_usd_price {
            update_token_price(
                min_base_token_liquidity_usd,
                &mut prices,
                token0_usd_price.clone(),
                &pool.token0,
                &pool.token1,
            )?;
        } else if let Some(token1_usd_price) = token1_usd_price {
            update_token_price(
                min_base_token_liquidity_usd,
                &mut prices,
                token1_usd_price.clone(),
                &pool.token1,
                &pool.token0,
            )?;
        }
    }

    // add base token prices to prices map
    for (address, price) in base_token_usd_prices.iter() {
        prices.insert(
            *address,
            TemporaryTokenPrice {
                price: price.clone(),
                liquidity: f64::INFINITY,
            },
        );
    }

    Ok(prices
        .into_iter()
        .map(|(address, wrapped_price)| (address, wrapped_price.price.with_scale(PRICES_SCALE)))
        .collect())
}

#[derive(Error, Debug)]
pub enum UpdateTokenPriceError {
    #[error("Could not convert USD liquidity {0} to f64")]
    ConvertLiquidity(BigDecimal),
}

fn update_token_price(
    min_base_token_liquidity_usd: f64,
    prices: &mut HashMap<Address, TemporaryTokenPrice>,
    base_token_usd_price: BigDecimal,
    base_token: &SubgraphFetchedToken,
    quote_token: &SubgraphFetchedToken,
) -> Result<(), UpdateTokenPriceError> {
    let base_token_liquidity = base_token.tvl.clone() * base_token_usd_price.clone();
    let base_token_liquidity =
        base_token_liquidity
            .clone()
            .to_f64()
            .ok_or(UpdateTokenPriceError::ConvertLiquidity(
                base_token_liquidity,
            ))?;

    if base_token_liquidity >= min_base_token_liquidity_usd {
        let price = base_token_usd_price * quote_token.price.clone();
        if !price.is_zero() {
            let quote_token_price =
                prices
                    .entry(quote_token.address)
                    .or_insert(TemporaryTokenPrice {
                        price: BD_0.clone(),
                        liquidity: 0f64,
                    });
            if base_token_liquidity > quote_token_price.liquidity {
                quote_token_price.liquidity = base_token_liquidity;
                quote_token_price.price = price;
            }
        }
    }

    Ok(())
}
