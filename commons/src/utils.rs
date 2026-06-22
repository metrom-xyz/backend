use std::{collections::HashSet, hash::Hash, str::FromStr};

use alloy::primitives::{
    I256, U160, U256,
    aliases::I24,
    ruint::FromUintError,
    utils::{format_units, parse_units},
};
use anyhow::Context;
use bigdecimal::{BigDecimal, ToPrimitive};
use chrono::{DateTime, NaiveDateTime};
use thiserror::Error;
use uniswap_v3_sdk::utils::{
    get_amount_0_delta, get_amount_1_delta, get_sqrt_ratio_at_tick, get_tick_at_sqrt_ratio,
};

macro_rules! impl_humanize_amount {
    ($name:ident, $type:ty) => {
        pub fn $name(amount: $type, decimals: u8) -> anyhow::Result<f64> {
            Ok(format_units(amount, decimals)?.parse::<f64>()?)
        }
    };
}

impl_humanize_amount!(humanize_u256, U256);
impl_humanize_amount!(humanize_i256, I256);

macro_rules! impl_dehumanize_amount {
    ($name:ident, $type:ty) => {
        pub fn $name(amount: f64, decimals: u8) -> anyhow::Result<$type> {
            Ok(parse_units(&amount.to_string(), decimals)?.into())
        }
    };
}

impl_dehumanize_amount!(dehumanize_u256, U256);
impl_dehumanize_amount!(dehumanize_i256, I256);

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

fn sqrt_price_x96_at_tick(tick: i32) -> anyhow::Result<U160> {
    let tick: I24 = tick
        .try_into()
        .with_context(|| format!("Could not convert tick {tick} to i24"))?;

    let sqrt_price_x96 = get_sqrt_ratio_at_tick(tick)
        .with_context(|| format!("Could not convert tick {tick} to sqrt price x96"))?;

    Ok(sqrt_price_x96)
}

pub fn tick_at_sqrt_price_x96(sqrt_price_x96: U256) -> anyhow::Result<i32> {
    let tick: I24 = get_tick_at_sqrt_ratio(sqrt_price_x96)
        .with_context(|| format!("Could not convert sqrt price x96 {sqrt_price_x96} to tick"))?;
    i32::try_from(tick).with_context(|| format!("Could not convert tick {tick} to i32"))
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

pub fn decode_vector_query<O: FromStr + Eq + Hash>(query: String) -> Result<HashSet<O>, O::Err> {
    if query.is_empty() {
        return Ok(HashSet::new());
    }

    let mut out: HashSet<O> = HashSet::new();
    for string in query.split(",") {
        out.insert(string.parse()?);
    }

    Ok(out)
}

pub fn sqrt_price_to_price(
    sqrt_price_x: U256,
    fraction_part_bits: i64,
    token0_decimals: i32,
    token1_decimals: i32,
) -> anyhow::Result<f64> {
    let price_x = sqrt_price_x * sqrt_price_x;
    let price_x: BigDecimal = price_x.to_string().parse().with_context(|| {
        format!(
            "Could not convert price x{} {} to bigdecimal",
            fraction_part_bits * 2,
            sqrt_price_x
        )
    })?;
    let q192 = BigDecimal::from(2u64).powi(fraction_part_bits * 2);

    let t0_multiplier = BigDecimal::from(10).powi(token0_decimals as i64);
    let t1_multiplier = BigDecimal::from(10).powi(token1_decimals as i64);
    let out = price_x / q192 * t0_multiplier / t1_multiplier;
    let out = out
        .to_f64()
        .with_context(|| format!("Could not convert output price {out} to f64"))?;

    Ok(out)
}

#[cfg(test)]
mod test {
    use std::collections::HashSet;

    use crate::{constants::U256_Q32, types::address::Address};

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

        assert_eq!(tvls.0, "3459949831134217999".parse::<U256>().unwrap());
        assert_eq!(tvls.1, "21625878601".parse::<U256>().unwrap());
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
        assert_eq!(tvls.1, "303991464".parse::<U256>().unwrap());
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

        assert_eq!(tvls.0, "471298621140292789".parse::<U256>().unwrap());
        assert_eq!(tvls.1, U256::ZERO);
    }

    #[test]
    pub fn test_uniswap_v3_concentrated_liquidity_token_tvls_velodrome_scenario_1() {
        let tvls = uniswap_v3_concentrated_liquidity_token_tvls(
            -276250,
            -276050,
            "135292531282135864".parse().unwrap(),
            -276241,
            "79560720874020762117318".parse().unwrap(),
        )
        .unwrap();

        assert_eq!(tvls.0, "1275440429877346052304".parse::<U256>().unwrap());
        assert_eq!(tvls.1, "66223262".parse::<U256>().unwrap());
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

        assert_eq!(tvls.0, "97731867953783642865".parse::<U256>().unwrap());
        assert_eq!(tvls.1, "119784340989815051628".parse::<U256>().unwrap());
    }

    #[test]
    pub fn test_uniswap_v3_concentrated_liquidity_token_tvls_velodrome_scenario_3() {
        let tvls = uniswap_v3_concentrated_liquidity_token_tvls(
            -276250,
            -276050,
            "135292531282135864".parse().unwrap(),
            -276241,
            "79560720874020762117318".parse().unwrap(),
        )
        .unwrap();

        assert_eq!(tvls.0, "1275440429877346052304".parse::<U256>().unwrap());
        assert_eq!(tvls.1, "66223262".parse::<U256>().unwrap());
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

        assert_eq!(tvls.0, "870796653158133952".parse::<U256>().unwrap());
        assert_eq!(tvls.1, "1114041".parse::<U256>().unwrap());
    }

    #[test]
    fn test_decode_vector_query_empty_string() {
        assert_eq!(
            decode_vector_query::<Address>("".into()).unwrap(),
            HashSet::new()
        );
    }

    #[test]
    fn test_decode_vector_query_decode_addresses() {
        let out: HashSet<Address> = decode_vector_query(
            "0x0000000000000000000000000000000000000001,0x0000000000000000000000000000000000000001,0x0000000000000000000000000000000000000002"
                .into(),
        )
        .unwrap();

        assert_eq!(out.len(), 2);

        let mut out: Vec<Address> = out.into_iter().collect();
        out.sort();
        let mut iter = out.into_iter();

        assert_eq!(
            iter.next().unwrap(),
            "0x0000000000000000000000000000000000000001"
                .parse()
                .unwrap()
        );
        assert_eq!(
            iter.next().unwrap(),
            "0x0000000000000000000000000000000000000002"
                .parse()
                .unwrap()
        );
    }

    #[test]
    fn test_sqrt_price_to_price() {
        assert_eq!(
            sqrt_price_to_price("79286042659775729355619462285".parse().unwrap(), 96, 6, 6)
                .unwrap(),
            1.0014616339909506
        );
        assert_eq!(
            sqrt_price_to_price(
                "1467303988014341991605827101842823".parse().unwrap(),
                96,
                6,
                18
            )
            .unwrap(),
            0.00034298966051570054
        );
        assert_eq!(
            sqrt_price_to_price(
                "1461785155210161536097189864339609".parse().unwrap(),
                96,
                6,
                18
            )
            .unwrap(),
            0.000340414403027222
        );
    }

    #[test]
    fn test_sqrt_price_to_price_scenario_1() {
        assert_eq!(
            sqrt_price_to_price("18438577943665756822".parse().unwrap(), 64, 6, 6).unwrap(),
            0.9991148223781718
        );
        assert_eq!(
            sqrt_price_to_price("18476321380825511900".parse().unwrap(), 64, 6, 6).unwrap(),
            1.0032093489195262
        );
        assert_eq!(
            sqrt_price_to_price(
                "1467303988014341991605827101842823".parse().unwrap(),
                96,
                6,
                18
            )
            .unwrap(),
            0.00034298966051570054
        );
        assert_eq!(
            sqrt_price_to_price(
                "1461785155210161536097189864339609".parse().unwrap(),
                96,
                6,
                18
            )
            .unwrap(),
            0.000340414403027222
        );
    }
}
