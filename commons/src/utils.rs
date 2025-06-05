use alloy::primitives::{
    bytes::{BufMut, BytesMut},
    ruint::FromUintError,
    utils::format_units,
    Bytes, I256, U256,
};
use chrono::{DateTime, NaiveDateTime, TimeDelta};
use thiserror::Error;

pub const MIN_TICK: i32 = -887272;
pub const MAX_TICK: i32 = -MIN_TICK;

#[derive(Error, Debug)]
pub enum NaiveDateTimeFromU256Error {
    #[error("Could not convert u256 to i64")]
    ToI64(#[source] FromUintError<i64>),
    #[error("Could not convert {0} to timestamp")]
    ToTimestamp(i64),
}

pub fn u256_to_naive_date_time(value: U256) -> Result<NaiveDateTime, NaiveDateTimeFromU256Error> {
    let timestamp: i64 = value
        .try_into()
        .map_err(NaiveDateTimeFromU256Error::ToI64)?;
    Ok(DateTime::from_timestamp(timestamp, 0)
        .ok_or(NaiveDateTimeFromU256Error::ToTimestamp(timestamp))?
        .naive_utc())
}

pub fn naive_date_time_to_u256(value: NaiveDateTime) -> U256 {
    U256::from(value.and_utc().timestamp())
}

pub fn f64_to_scaled_u256(value: f64) -> U256 {
    U256::from(f64::trunc(value * 1_000_000.0) as u64)
}

#[derive(Error, Debug)]
pub enum GetElapsedSecondsError {
    #[error("The duration from the given from to the given to is negative")]
    Negative,
}

pub fn get_elapsed_seconds(
    from: NaiveDateTime,
    to: NaiveDateTime,
) -> Result<f64, GetElapsedSecondsError> {
    let duration = to - from;
    if duration < TimeDelta::zero() {
        Err(GetElapsedSecondsError::Negative)
    } else {
        Ok(duration.num_seconds() as f64)
    }
}

macro_rules! impl_humanize_amount {
    ($name:ident, $type:ty) => {
        pub fn $name(amount: $type, decimals: u8) -> anyhow::Result<f64> {
            Ok(format_units(amount, decimals)?.parse::<f64>()?)
        }
    };
}

impl_humanize_amount!(humanize_u256, U256);
impl_humanize_amount!(humanize_i256, I256);

pub fn encode_carbon_order_id(strategy_id: Bytes, order_index: u8) -> Bytes {
    let mut id = BytesMut::from(&strategy_id[..]);
    id.put_u8(order_index);
    Bytes(id.freeze())
}

pub fn sqrt_price_x96_at_tick(tick: i32) -> U256 {
    let sqrt_price = 1.0001f64.powf(tick as f64 / 2.0);
    U256::from((sqrt_price * (1u128 << 96) as f64) as u128)
}

pub fn price_to_sqrt_price_x96(price: f64) -> U256 {
    let sqrt_price = price.sqrt();
    let scale = 2f64.powi(96);
    let sqrt_price_x96 = sqrt_price * scale;
    U256::from(sqrt_price_x96 as u128)
}

pub fn uniswap_v3_concentrated_liquidity_token_tvls(
    position_lower_tick: i32,
    position_upper_tick: i32,
    position_liquidity: U256,
    current_pool_tick: i32,
    current_pool_sqrt_price_x96: U256,
) -> anyhow::Result<(U256, U256)> {
    let lower_sqrt_price_x96 = sqrt_price_x96_at_tick(position_lower_tick);
    let upper_sqrt_price_x96 = sqrt_price_x96_at_tick(position_upper_tick);

    if current_pool_tick < position_lower_tick {
        // Position is above the current price → holds only token0
        let numerator = position_liquidity * (upper_sqrt_price_x96 - lower_sqrt_price_x96);
        let denominator = lower_sqrt_price_x96 * upper_sqrt_price_x96;

        Ok(((numerator << 96) / denominator, U256::ZERO))
    } else if current_pool_tick >= position_upper_tick {
        // Position is below the current price → holds only token1
        Ok((
            U256::ZERO,
            (position_liquidity * (upper_sqrt_price_x96 - lower_sqrt_price_x96)) >> 96,
        ))
    } else {
        // Position spans the current tick → holds both token0 and token1

        let token0_numerator =
            position_liquidity * (upper_sqrt_price_x96 - current_pool_sqrt_price_x96);
        let token0_denominator = current_pool_sqrt_price_x96 * upper_sqrt_price_x96;

        Ok((
            (token0_numerator << 96) / token0_denominator,
            (position_liquidity * (current_pool_sqrt_price_x96 - lower_sqrt_price_x96)) >> 96,
        ))
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    pub fn test_uniswap_v3_concentrated_liquidity_token_tvls_in_range() {
        let tvls = uniswap_v3_concentrated_liquidity_token_tvls(
            -198660,
            -197160,
            "8169749439172499".parse().unwrap(),
            -197599,
            "4057838455171525554118655".parse().unwrap(),
        )
        .unwrap();

        assert_eq!(tvls.0, "3459949831303634080".parse().unwrap());
        assert_eq!(tvls.1, "21625878601".parse().unwrap());
    }

    #[test]
    pub fn test_uniswap_v3_concentrated_liquidity_token_tvls_below_range() {
        let tvls = uniswap_v3_concentrated_liquidity_token_tvls(
            -204000,
            -201480,
            "60876320538293".parse().unwrap(),
            -197599,
            "4057838455171525554118655".parse().unwrap(), // sqrtPriceX96 at tick -60000
        )
        .unwrap();

        assert_eq!(tvls.0, U256::ZERO);
        assert_eq!(tvls.1, "303991464".parse().unwrap());
    }

    #[test]
    pub fn test_uniswap_v3_concentrated_liquidity_token_tvls_entirely_above_price() {
        let tvls = uniswap_v3_concentrated_liquidity_token_tvls(
            -344640,
            -344580,
            "5169630769578".parse().unwrap(),
            -345802,
            "2456207586240120590199".parse().unwrap(), // sqrtPriceX96 at tick -60000
        )
        .unwrap();

        assert_eq!(tvls.0, "471298621139370624".parse().unwrap());
        assert_eq!(tvls.1, U256::ZERO);
    }
}
