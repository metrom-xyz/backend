use chrono::DateTime;
use metrom_commons::types::{Address, BigDecimal, BigUint, GenericRejection};
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::db::Db;

#[derive(Deserialize)]
pub struct TvlMeasurementsQuery {
    pub chain_id: BigUint,
    pub pool: Address,
    pub from: i64,
    pub to: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TvlMeasurement {
    pub timestamp: i64,
    pub tvl: BigDecimal,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub measurements: Vec<TvlMeasurement>,
}

pub async fn get_measurements(
    db: Db,
    query: TvlMeasurementsQuery,
) -> Result<Box<dyn Reply>, Rejection> {
    let from = DateTime::from_timestamp(query.from, 0)
        .map(|date| date.naive_utc())
        .ok_or_else(|| {
            tracing::error!(
                "Could not convert from timestamp {} to naive date time",
                query.from
            );
            warp::reject::custom(GenericRejection)
        })?;

    let to = DateTime::from_timestamp(query.to, 0)
        .map(|date| date.naive_utc())
        .ok_or_else(|| {
            tracing::error!(
                "Could not convert to timestamp {} to naive date time",
                query.to
            );
            warp::reject::custom(GenericRejection)
        })?;

    let measurements = db
        .get_tvl_measurements(query.chain_id, query.pool, from, to)
        .await
        .map_err(|err| {
            tracing::error!("Could not get measurements from the database: {err:?}");
            warp::reject::custom(GenericRejection)
        })?
        .into_iter()
        .map(|(timestamp, tvl)| TvlMeasurement {
            timestamp: timestamp.and_utc().timestamp(),
            tvl,
        })
        .collect::<Vec<TvlMeasurement>>();

    Ok(Box::new(warp::reply::json(&Response { measurements })))
}
