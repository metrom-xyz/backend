use alloy::primitives::Address;
use chrono::NaiveDateTime;
use metrom_commons::types::specification::KpiSpecification;
use tokio_postgres::types::Type;

use super::{Db, ReadDbError, WriteDbError};

#[derive(Clone, Debug)]
pub struct MeasurableCampaign {
    pub pool_address: Address,
    pub kpi_specification: KpiSpecification,
}

impl Db {
    pub async fn get_measurable_tvl_campaigns(
        &self,
        chain_id: i32,
        measurement_time: NaiveDateTime,
    ) -> Result<Vec<MeasurableCampaign>, ReadDbError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT 
                    c.pool_address,
                    s.body -> 'kpi' AS kpi_specification
                FROM campaigns c
                    JOIN specifications s ON c.chain_id = s.chain_id
                        AND c.id = s.campaign_id
                WHERE c.chain_id = $1
                    AND c.valid = TRUE
                    AND c.from <= $2
                    AND (c.updated_at IS NULL OR c.updated_at < c.to)
                    AND s.body ? 'kpi' IS NOT NULL",
                &[
                    (&chain_id, Type::INT4),
                    (&measurement_time, Type::TIMESTAMP),
                ],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut campaigns = vec![];
        for row in rows.into_iter() {
            campaigns.push(MeasurableCampaign {
                pool_address: Address(row.try_get("pool_address").map_err(ReadDbError::Extract)?),
                kpi_specification: row
                    .try_get("kpi_specification")
                    .map_err(ReadDbError::Extract)?,
            })
        }

        Ok(campaigns)
    }

    pub async fn insert_tvl_measurements(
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
            .await
            .map_err(WriteDbError::Connect)?
            .execute(
                "INSERT INTO tvl_measurements(chain_id, measured_at, pool_address, value)
                SELECT $1, $2, pool_address, value
                FROM UNNEST ($3::BYTEA[], $4::DOUBLE PRECISION[])
                AS t(pool_address, value)",
                &[&chain_id, &measured_at, &pool_addresses, &values],
            )
            .await
            .map_err(WriteDbError::Write)?;

        Ok(())
    }

    pub async fn get_average_tvl_in_range(
        &self,
        chain_id: i32,
        pool_address: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> Result<Option<f64>, ReadDbError> {
        let rows = self
            .0
            .get()
            .await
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
            .await
            .map_err(ReadDbError::Fetch)?;

        Ok(if let Some(row) = rows.first() {
            let average: f64 = row.try_get("average_tvl").map_err(ReadDbError::Extract)?;
            Some(average)
        } else {
            None
        })
    }
}
