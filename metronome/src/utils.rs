use chrono::NaiveDateTime;
use lazy_static::lazy_static;
use metrom_commons::BigUint;
use num_traits::FromPrimitive;
use thiserror::Error;

lazy_static! {
    pub static ref MILLION_BIG_UINT: BigUint =
        BigUint(num_bigint::BigUint::from_u64(1_000_000).unwrap());
}

#[derive(Error, Debug)]
pub enum GetElapsedSecondsError {
    #[error("The duration from the given from to the given to is negative")]
    Negative,
    #[error("Could not convert seconds amount to BigUint")]
    ConvertBigUint,
}

pub fn get_elapsed_seconds(
    from: NaiveDateTime,
    to: NaiveDateTime,
) -> Result<BigUint, GetElapsedSecondsError> {
    let duration_seconds = to.signed_duration_since(from).num_seconds();
    if duration_seconds < 0 {
        Err(GetElapsedSecondsError::Negative)
    } else {
        Ok(BigUint(
            num_bigint::BigUint::from_i64(duration_seconds)
                .ok_or(GetElapsedSecondsError::ConvertBigUint)?,
        ))
    }
}
