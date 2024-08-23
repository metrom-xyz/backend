use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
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

#[derive(Error, Debug)]
pub enum UpdateTokenPricesAndTvlMeasurementsError {
    #[error("Could not fetch base token USD prices")]
    FetchBaseTokenUsdPrices(#[source] FetchPricesError),
    #[error("Could not resolve token")]
    ResolveTokenPrices(#[source] UpdateTokenPriceError),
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
        resolve_token_prices(min_base_token_liquidity_usd, &pools, base_token_usd_prices)
            .map_err(UpdateTokenPricesAndTvlMeasurementsError::ResolveTokenPrices)?;
    tracing::info!("{} token prices resolved", token_prices.len());

    tracing::info!("Measuring TVLs");
    let mut tvl_measurements = vec![];
    for pool in pools.into_iter() {
        let token0_usd_price = token_prices.get(&pool.token0.address).cloned();
        let token1_usd_price = token_prices.get(&pool.token0.address).cloned();

        if token0_usd_price.is_none() && token1_usd_price.is_none() {
            // a price could not be determined for both tokens in the pair, skip
            continue;
        }

        let tvl = ((token0_usd_price.unwrap() * pool.token0.tvl)
            + (token1_usd_price.unwrap() * pool.token1.tvl))
            .with_scale(PRICES_SCALE);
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

    let token_price_measurements = token_prices
        .into_iter()
        .filter(|(_, price)| !price.is_zero())
        .map(|(token_address, price)| TokenPriceMeasurement {
            chain_id: chain_id.clone(),
            token_address,
            block_number: latest_valid_block.number.clone(),
            block_timestamp: latest_valid_block.timestamp,
            price,
        })
        .collect::<Vec<TokenPriceMeasurement>>();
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
    base_token_usd_prices: HashMap<Address, BigDecimal>,
) -> Result<HashMap<Address, BigDecimal>, UpdateTokenPriceError> {
    let mut prices: HashMap<Address, TemporaryTokenPrice> = HashMap::new();

    // we start by finding the prices of those tokens that are directly paired
    // with base tokens, and then we use these prices to potentially resolve prices
    // for pairs with no base tokens in them
    for pool in pools.iter() {
        let token0_usd_price = base_token_usd_prices.get(&pool.token0.address);
        let token1_usd_price = base_token_usd_prices.get(&pool.token1.address);

        if token0_usd_price.is_some() && token1_usd_price.is_some() {
            // should never happen unless an error happ                             ens fetching a base token price,
            // as only pairs with at least a base token in the pool are considered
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
    for (address, price) in base_token_usd_prices.into_iter() {
        prices.insert(
            address,
            TemporaryTokenPrice {
                price,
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
