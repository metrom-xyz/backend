use std::{collections::HashMap, sync::Arc};

use anyhow::Context;
use metrom_commons::{
    constants::U256_Q32, types::address::Address,
    utils::uniswap_v3_concentrated_liquidity_token_tvls,
};
use metrom_data_sources::{
    humanize_u256,
    traits::amm::{
        concentrated_liquidity::ConcentratedLiquidityAmmPool,
        full_range_liquidity::FullRangeLiquidityAmmPool,
    },
};
use metrom_points_commons::SupportedAmm;

use crate::{
    constants::{BIPS_SCALE, POINTS_SCALE},
    types::{
        campaign::PriceRange,
        positions::{ConcentratedLiquidityAmmPoolPosition, FullRangeLiquidityAmmPoolPosition},
    },
};

#[cfg_attr(test, derive(Clone))]
pub struct ConcentratedAmmPoolPositionWeightData {
    pub amm: SupportedAmm,
    pub amm_pool: ConcentratedLiquidityAmmPool,
    pub invert_tokens: bool,
    pub weight_target_token: Option<Address>,
    pub resolved_token_prices: Arc<HashMap<Address, f64>>,
    pub price_range: Option<PriceRange>,
}

pub fn concentrated_amm_pool_position_weight(
    position: &ConcentratedLiquidityAmmPoolPosition,
    data: &ConcentratedAmmPoolPositionWeightData,
) -> anyhow::Result<f64> {
    let token0_usd_price = *data
        .resolved_token_prices
        .get(&data.amm_pool.token0.address)
        .with_context(|| {
            format!(
                "Could not get USD token price for token 0 {}",
                data.amm_pool.token0.address
            )
        })?;
    let token1_usd_price = *data
        .resolved_token_prices
        .get(&data.amm_pool.token1.address)
        .with_context(|| {
            format!(
                "Could not get USD token price for token 1 {}",
                data.amm_pool.token1.address
            )
        })?;

    let sqrt_price_x96 = match data.amm {
        // croc works with q64, not q96
        SupportedAmm::Croc => data.amm_pool.sqrt_price_x96 * U256_Q32,
        _ => data.amm_pool.sqrt_price_x96,
    };

    let (token0_tvl, token1_tvl) = uniswap_v3_concentrated_liquidity_token_tvls(
        position.lower_tick,
        position.upper_tick,
        position.liquidity,
        data.amm_pool.tick,
        sqrt_price_x96,
    )?;

    let token0_tvl = humanize_u256(
        token0_tvl,
        if data.invert_tokens {
            data.amm_pool.token1.decimals
        } else {
            data.amm_pool.token0.decimals
        } as u8,
    )?;
    let token1_tvl = humanize_u256(
        token1_tvl,
        if data.invert_tokens {
            data.amm_pool.token0.decimals
        } else {
            data.amm_pool.token1.decimals
        } as u8,
    )?;

    let token0_usd_tvl = token0_tvl * token0_usd_price;
    let token1_usd_tvl = token1_tvl * token1_usd_price;

    if let Some(weight_target_token) = data.weight_target_token {
        if weight_target_token == data.amm_pool.token0.address {
            Ok(token0_usd_tvl)
        } else if weight_target_token == data.amm_pool.token1.address {
            Ok(token1_usd_tvl)
        } else {
            anyhow::bail!(
                "A weight target token was specified ({}) but it's not in the targeted pool, which contains {} and {}",
                weight_target_token,
                data.amm_pool.token0.address,
                data.amm_pool.token1.address
            );
        }
    } else {
        Ok(token0_usd_tvl + token1_usd_tvl)
    }
}

pub struct FullRangeAmmPoolPositionWeightData {
    pub amm_pool: FullRangeLiquidityAmmPool,
    pub resolved_token_prices: Arc<HashMap<Address, f64>>,
    pub weight_target_token: Option<Address>,
}

pub fn full_range_amm_pool_position_weight(
    position: &FullRangeLiquidityAmmPoolPosition,
    data: &FullRangeAmmPoolPositionWeightData,
) -> anyhow::Result<f64> {
    let multiplier = position.liquidity * BIPS_SCALE / data.amm_pool.liquidity;
    let multiplier: i32 = multiplier.try_into()?;
    let multiplier = (multiplier as f64) / 10_000.0;

    let mut weight = 0.0;
    for token in data.amm_pool.tokens.iter() {
        let usd_price = data
            .resolved_token_prices
            .get(&token.address)
            .with_context(|| {
                format!(
                    "Could not get resolved token price for token {}",
                    token.address
                )
            })?;
        if data
            .weight_target_token
            .is_none_or(|address| address == token.address)
        {
            weight += token.tvl * multiplier * usd_price;
        }
    }

    Ok(weight)
}

pub fn scale_points(amount: f64) -> f64 {
    (amount * POINTS_SCALE).round() / POINTS_SCALE
}

#[cfg(test)]
mod test {
    use chrono::Utc;
    use metrom_data_sources::traits::amm::concentrated_liquidity::TokenAddressWithDecimals;

    use crate::types::positions::BasePosition;

    use super::*;

    #[test]
    fn concentrated_amm_pool_position_weight_scenario_1() {
        let token0_address = Address::random();
        let token1_address = Address::random();
        let mut prices = HashMap::new();
        prices.insert(token0_address, 1.0);
        prices.insert(token1_address, 1.0);

        let weight = concentrated_amm_pool_position_weight(
            &ConcentratedLiquidityAmmPoolPosition {
                base: BasePosition {
                    id: "0x10".parse().unwrap(),
                    owner: Address::random(),
                    last_accrued_at: Utc::now().naive_utc(),
                    weight: 0.0,
                    minimum_weight: 0.0,
                    tokenized_vault_id: None,
                },
                lower_tick: -276250,
                upper_tick: -276050,
                liquidity: "135292531282135864".parse().unwrap(),
            },
            &ConcentratedAmmPoolPositionWeightData {
                amm: SupportedAmm::Velodrome,
                amm_pool: ConcentratedLiquidityAmmPool {
                    token0: TokenAddressWithDecimals {
                        address: token0_address,
                        decimals: 18,
                    },
                    token1: TokenAddressWithDecimals {
                        address: token1_address,
                        decimals: 6,
                    },
                    tick: -276241,
                    sqrt_price_x96: "79560720874020762117318".parse().unwrap(),
                },
                invert_tokens: false,
                weight_target_token: Some(token0_address),
                resolved_token_prices: Arc::new(prices),
                price_range: None,
            },
        )
        .unwrap();

        assert_eq!(weight, 1275.440429877346);
    }
}
