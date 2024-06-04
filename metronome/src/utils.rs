use chrono::{NaiveDateTime, Utc};
use cron::Schedule;
use lazy_static::lazy_static;
use metrom_commons::types::BigUint;
use num_traits::FromPrimitive;
use thiserror::Error;
use tokio::time::sleep;

lazy_static! {
    pub static ref MILLION_BIG_UINT: BigUint =
        BigUint::new(num_bigint::BigUint::from_u64(1_000_000).unwrap());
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
        Ok(BigUint::new(
            num_bigint::BigUint::from_i64(duration_seconds)
                .ok_or(GetElapsedSecondsError::ConvertBigUint)?,
        ))
    }
}

#[derive(Error, Debug)]
pub enum ShouldProcessSchedule {
    #[error("No upcoming time for given schedule")]
    NoUpcoming,
    #[error("Could not convert chrono signed duration to standard library duration")]
    ConvertDuration(#[source] chrono::OutOfRangeError),
}

pub async fn should_process_schedule(
    next: NaiveDateTime,
    schedule: &Schedule,
    wait_until_next: bool,
) -> Result<Option<NaiveDateTime>, ShouldProcessSchedule> {
    let next_duration = next.signed_duration_since(Utc::now().naive_utc());

    let scheduled_time = schedule
        .after(&next.and_utc())
        .next()
        .ok_or(ShouldProcessSchedule::NoUpcoming)?
        .naive_utc();

    if next_duration.num_seconds() <= 0 {
        Ok(Some(scheduled_time))
    } else if wait_until_next {
        let duration = next_duration
            .to_std()
            .map_err(ShouldProcessSchedule::ConvertDuration)?;
        sleep(duration).await;
        Ok(Some(scheduled_time))
    } else {
        Ok(None)
    }
}
