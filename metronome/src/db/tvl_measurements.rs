use chrono::NaiveDateTime;
use metrom_commons::types::{amm_pool_id::AmmPoolId, chain_type::ChainType};
use tokio_postgres::types::Type;
use tracing::Instrument;

use super::Db;

impl Db {
    pub async fn insert_amm_pool_tvl_measurements(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        measured_at: NaiveDateTime,
        measurements: Vec<(AmmPoolId, f64)>,
    ) -> anyhow::Result<()> {
        let (pool_ids, values) =
            measurements
                .into_iter()
                .fold((vec![], vec![]), |mut acc, measurement| {
                    acc.0.push(measurement.0);
                    acc.1.push(measurement.1);
                    acc
                });

        self.0
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO tvl_measurements(chain_type, chain_id, measured_at, pool_id, value)
                SELECT $1, $2, $3, pool_id, value
                FROM UNNEST ($4::BYTEA[], $5::DOUBLE PRECISION[])
                AS t(pool_id, value)",
                &[&chain_type, &chain_id, &measured_at, &pool_ids, &values],
            )
            .in_current_span()
            .await?;

        Ok(())
    }

    pub async fn get_average_amm_pool_tvl_in_range(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Option<f64>> {
        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT AVG(value) AS average_tvl
                FROM tvl_measurements
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND pool_id = $3
                    AND measured_at BETWEEN $4 AND $5",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&pool_id, Type::BYTEA),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .in_current_span()
            .await?;

        Ok(if let Some(row) = rows.first() {
            row.try_get("average_tvl")?
        } else {
            None
        })
    }
}
