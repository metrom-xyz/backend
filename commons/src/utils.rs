use alloy::primitives::{
    bytes::{BufMut, BytesMut},
    ruint::FromUintError,
    utils::format_units,
    Bytes, I256, U256,
};
use chrono::{DateTime, NaiveDateTime, TimeDelta};
use thiserror::Error;

use crate::types::positions::ConcentratedAmmPoolLiquidityPosition;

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

pub fn sqrt_price_at_tick(tick: i32) -> U256 {
    let sqrt_price = 1.0001f64.powf(tick as f64 / 2.0);
    U256::from((sqrt_price * (1u128 << 96) as f64) as u128)
}

pub fn uniswap_v3_concentrated_liquidity_token_tvls(
    position: &ConcentratedAmmPoolLiquidityPosition,
    current_pool_tick: i32,
) -> anyhow::Result<(U256, U256)> {
    let lower_sqrt_price = sqrt_price_at_tick(position.lower_tick);
    let upper_sqrt_price = sqrt_price_at_tick(position.upper_tick);

    if current_pool_tick < position.lower_tick {
        // Position is above the current price → holds only token0
        let numerator = position.liquidity * (upper_sqrt_price - lower_sqrt_price);
        let denominator = (lower_sqrt_price * upper_sqrt_price) >> 96;

        Ok((numerator / denominator, U256::ZERO))
    } else if current_pool_tick >= position.upper_tick {
        // Position is below the current price → holds only token1

        Ok((
            U256::ZERO,
            (position.liquidity * (upper_sqrt_price - lower_sqrt_price)) >> 96,
        ))
    } else {
        // Position spans the current tick → holds both token0 and token1
        let current_pool_sqrt_price = sqrt_price_at_tick(current_pool_tick);

        let token0_numerator = position.liquidity * (upper_sqrt_price - current_pool_sqrt_price);
        let token0_denominator = (current_pool_sqrt_price * upper_sqrt_price) >> 96;

        Ok((
            token0_numerator / token0_denominator,
            (position.liquidity * (current_pool_sqrt_price - lower_sqrt_price)) >> 96,
        ))
    }
}
