use alloy::primitives::Address;
use chrono::NaiveDateTime;
use tokio_postgres::types::Type;
use tracing::Instrument;

use super::{Db, ReadDbError, WriteDbError};

impl Db {
    pub async fn insert_amm_pool_tvl_measurements(
        &self,
        chain_id: i32,
        measured_at: NaiveDateTime,
        measurements: Vec<(Address, f64)>,
    ) -> Result<(), WriteDbError> {
        let (pool_addresses, values) =
            measurements
                .into_iter()
                .fold((vec![], vec![]), |mut acc, measurement| {
                    acc.0.push(measurement.0 .0);
                    acc.1.push(measurement.1);
                    acc
                });

        self.0
            .get()
            .in_current_span()
            .await
            .map_err(WriteDbError::Connect)?
            .execute(
                "INSERT INTO tvl_measurements(chain_id, measured_at, pool_address, value)
                SELECT $1, $2, pool_address, value
                FROM UNNEST ($3::BYTEA[], $4::DOUBLE PRECISION[])
                AS t(pool_address, value)",
                &[&chain_id, &measured_at, &pool_addresses, &values],
            )
            .in_current_span()
            .await
            .map_err(WriteDbError::Write)?;

        Ok(())
    }

    pub async fn get_average_amm_pool_tvl_in_range(
        &self,
        chain_id: i32,
        pool_address: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> Result<Option<f64>, ReadDbError> {
        let rows = self
            .0
            .get()
            .in_current_span().await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT AVG(value) AS average_tvl FROM tvl_measurements WHERE chain_id = $1 AND pool_address = $2 AND measured_at BETWEEN $3 AND $4",
                &[
                    (&chain_id, Type::INT4),
                    (&pool_address.0, Type::BYTEA),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .in_current_span().await
            .map_err(ReadDbError::Fetch)?;

        Ok(if let Some(row) = rows.first() {
            row.try_get("average_tvl").map_err(ReadDbError::Extract)?
        } else {
            None
        })
    }
}
