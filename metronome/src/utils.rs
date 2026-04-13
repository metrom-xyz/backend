use alloy::primitives::U256;
use anyhow::Context;
use chrono::{NaiveDateTime, TimeDelta};

pub fn checked_mul<I>(factors: I) -> anyhow::Result<U256>
where
    I: IntoIterator<Item = U256>,
{
    let mut factors = factors.into_iter();
    let mut product = factors
        .next()
        .ok_or(anyhow::anyhow!("No values to multiply"))?;
    for factor in factors {
        product = product.checked_mul(factor).ok_or(anyhow::anyhow!(
            "Overflow in multiplication between {product} and {factor}"
        ))?;
    }

    Ok(product)
}

pub fn checked_div(dividend: U256, divisor: U256) -> anyhow::Result<U256> {
    dividend.checked_div(divisor).ok_or(anyhow::anyhow!(
        "Error in division between {dividend} and {divisor}"
    ))
}

pub fn checked_mul_div(factor1: U256, factor2: U256, divisor: U256) -> anyhow::Result<U256> {
    let product = factor1.checked_mul(factor2).ok_or(anyhow::anyhow!(
        "Could not multiply {factor1} by {factor2} for mul div operation"
    ))?;
    product.checked_div(divisor).ok_or(anyhow::anyhow!(
        "Could not divide {product} by {divisor} for mul div operation"
    ))
}

pub fn f64_to_ppm(value: f64) -> U256 {
    U256::from((value * 1_000_000.0).trunc() as u128)
}

pub fn ppm_to_f64(value: U256) -> anyhow::Result<f64> {
    let value: f64 = value
        .try_into()
        .with_context(|| format!("Could not convert ppm value {value} to f64"))?;
    Ok(value / 1_000_000.0)
}

pub fn get_elapsed_seconds(from: NaiveDateTime, to: NaiveDateTime) -> anyhow::Result<U256> {
    let duration = to - from;
    if duration < TimeDelta::zero() {
        anyhow::bail!("The duration from the given from to the given to is negative")
    } else {
        let seconds = duration.num_seconds();
        seconds
            .try_into()
            .with_context(|| format!("Could not convert i64 value {seconds} to U256"))
    }
}
