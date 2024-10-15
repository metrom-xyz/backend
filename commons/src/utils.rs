use alloy::primitives::{ruint::FromUintError, U256};
use chrono::{DateTime, NaiveDateTime};
use thiserror::Error;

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
