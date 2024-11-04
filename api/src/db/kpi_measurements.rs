use alloy::primitives::B256;
use chrono::NaiveDateTime;
use tokio_postgres::types::Type;

use super::{Db, ReadDbError};

pub struct KpiMeasurement {
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub percentage: f64,
}

impl Db {
    pub async fn get_kpi_measurements(
        &self,
        chain_id: i32,
        campaign_id: B256,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> Result<Vec<KpiMeasurement>, ReadDbError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT
                    date_trunc('hour', \"from\") + INTERVAL '1 hour' * floor(extract(hour FROM \"from\")) AS interval_start,
                    date_trunc('hour', \"from\") + INTERVAL '1 hour' * (floor(extract(hour FROM \"from\")) + 1) AS interval_end,
                    AVG(percentage) AS percentage
                FROM kpi_measurements
                WHERE chain_id = $1 AND campaign_id = $2 AND \"from\" >= $3 AND \"to\" <= $4
                GROUP BY interval_start, interval_end
                ORDER BY interval_start",
                &[
                    (&chain_id, Type::INT4),
                    (&campaign_id, Type::BYTEA),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut measurements = vec![];
        for row in rows.into_iter() {
            measurements.push(KpiMeasurement {
                from: row
                    .try_get("interval_start")
                    .map_err(ReadDbError::Deserialize)?,
                to: row
                    .try_get("interval_end")
                    .map_err(ReadDbError::Deserialize)?,
                percentage: row
                    .try_get("percentage")
                    .map_err(ReadDbError::Deserialize)?,
            });
        }

        Ok(measurements)
    }
}
