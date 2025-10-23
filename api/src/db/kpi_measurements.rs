use alloy::primitives::B256;
use chrono::NaiveDateTime;
use metrom_commons::types::chain_type::ChainType;
use tokio_postgres::types::Type;

use super::Db;

pub struct KpiMeasurement {
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub percentage: f64,
}

impl Db {
    pub async fn get_kpi_measurements(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        campaign_id: B256,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<KpiMeasurement>> {
        let rows = self
            .metronome
            .get()
            .await?
            .query_typed(
                "SELECT
                    date_trunc('hour', \"from\") AS interval_start,
                    date_trunc('hour', \"from\") + INTERVAL '1 hour' AS interval_end,
                    AVG(percentage) AS percentage
                FROM kpi_measurements
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND campaign_id = $3 AND \"from\" >= $4 AND \"to\" <= $5
                GROUP BY interval_start, interval_end
                ORDER BY interval_start",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&campaign_id, Type::BYTEA),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .await?;

        let mut measurements = vec![];
        for row in rows.into_iter() {
            measurements.push(KpiMeasurement {
                from: row.try_get("interval_start")?,
                to: row.try_get("interval_end")?,
                percentage: row.try_get("percentage")?,
            });
        }

        Ok(measurements)
    }
}
