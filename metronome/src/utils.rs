use alloy::primitives::U256;
use chrono::{NaiveDateTime, TimeDelta};

pub fn f64_to_scaled_u256(value: f64) -> U256 {
    U256::from(f64::trunc(value * 1_000_000.0) as u64)
}

pub fn get_elapsed_seconds(from: NaiveDateTime, to: NaiveDateTime) -> anyhow::Result<f64> {
    let duration = to - from;
    if duration < TimeDelta::zero() {
        anyhow::bail!("The duration from the given from to the given to is negative")
    } else {
        Ok(duration.num_seconds() as f64)
    }
}
