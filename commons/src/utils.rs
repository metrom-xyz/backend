use alloy::primitives::{
    Bytes, I256, U160, U256,
    aliases::I24,
    bytes::{BufMut, BytesMut},
    ruint::FromUintError,
    utils::format_units,
};
use anyhow::Context;
use chrono::{DateTime, NaiveDateTime, TimeDelta};
use thiserror::Error;
use uniswap_v3_sdk::utils::{get_amount_0_delta, get_amount_1_delta, get_sqrt_ratio_at_tick};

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

fn sqrt_price_x96_at_tick(tick: i32) -> anyhow::Result<U160> {
    let tick: I24 = tick
        .try_into()
        .with_context(|| format!("Could not convert tick {tick} to i24"))?;

    let sqrt_price_x96 = get_sqrt_ratio_at_tick(tick)
        .with_context(|| format!("Could not convert tick {tick} to sqrt price x96"))?;

    Ok(sqrt_price_x96)
}

pub fn uniswap_v3_concentrated_liquidity_token_tvls(
    position_lower_tick: i32,
    position_upper_tick: i32,
    position_liquidity: U256,
    current_pool_tick: i32,
    current_pool_sqrt_price_x96: U256,
) -> anyhow::Result<(U256, U256)> {
    let lower_sqrt_price_x96 = sqrt_price_x96_at_tick(position_lower_tick).with_context(|| {
        format!("Could not convert positions's lower tick {position_lower_tick} to sqrt price x96")
    })?;
    let upper_sqrt_price_x96 = sqrt_price_x96_at_tick(position_upper_tick).with_context(|| {
        format!("Could not convert positions's upper tick {position_upper_tick} to sqrt price x96")
    })?;

    let position_liquidity: u128 = position_liquidity.try_into()?;
    let current_pool_sqrt_price_x96 = current_pool_sqrt_price_x96.to::<U160>();

    Ok(if current_pool_tick < position_lower_tick {
        (
            get_amount_0_delta(
                lower_sqrt_price_x96,
                upper_sqrt_price_x96,
                position_liquidity,
                false,
            )?,
            U256::ZERO,
        )
    } else if current_pool_tick < position_upper_tick {
        (
            get_amount_0_delta(
                current_pool_sqrt_price_x96,
                upper_sqrt_price_x96,
                position_liquidity,
                false,
            )?,
            get_amount_1_delta(
                lower_sqrt_price_x96,
                current_pool_sqrt_price_x96,
                position_liquidity,
                false,
            )?,
        )
    } else {
        (
            U256::ZERO,
            get_amount_1_delta(
                lower_sqrt_price_x96,
                upper_sqrt_price_x96,
                position_liquidity,
                false,
            )?,
        )
    })
}

#[cfg(test)]
mod test {
    use crate::constants::U256_Q32;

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

        assert_eq!(tvls.0, "3459949831134217999".parse().unwrap());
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

        assert_eq!(tvls.0, "471298621140292789".parse().unwrap());
        assert_eq!(tvls.1, U256::ZERO);
    }

    #[test]
    pub fn test_uniswap_v3_concentrated_liquidity_token_tvls_velodrome_scenario_1() {
        let tvls = uniswap_v3_concentrated_liquidity_token_tvls(
            -276450,
            -276200,
            "1964799596295725".parse().unwrap(),
            -276241,
            "79558028405896336695394".parse().unwrap(),
        )
        .unwrap();

        assert_eq!(tvls.0, "3999536714982757194".parse().unwrap());
        assert_eq!(tvls.1, "20516560".parse().unwrap());
    }

    #[test]
    pub fn test_uniswap_v3_concentrated_liquidity_token_tvls_velodrome_scenario_2() {
        let tvls = uniswap_v3_concentrated_liquidity_token_tvls(
            -350,
            450,
            "5490830573527641821989".parse().unwrap(),
            89,
            "79582188516856151623212808063".parse().unwrap(),
        )
        .unwrap();

        assert_eq!(tvls.0, "97731867953783642865".parse().unwrap());
        assert_eq!(tvls.1, "119784340989815051628".parse().unwrap());
    }

    #[test]
    pub fn test_uniswap_v3_concentrated_liquidity_token_tvls_ambient() {
        let current_pool_price_x64: U256 = "18447220528609".parse().unwrap();
        let tvls = uniswap_v3_concentrated_liquidity_token_tvls(
            -276328,
            -276320,
            "4962832269101056".parse().unwrap(),
            -276324,
            current_pool_price_x64 * U256_Q32,
        )
        .unwrap();

        assert_eq!(tvls.0, "870796653158133952".parse().unwrap());
        assert_eq!(tvls.1, "1114041".parse().unwrap());
    }
}
