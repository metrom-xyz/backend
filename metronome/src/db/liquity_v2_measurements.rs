use chrono::NaiveDateTime;
use metrom_commons::types::{address::Address, chain_type::ChainType};
use tokio_postgres::types::Type;
use tracing::Instrument;

use super::Db;

pub struct InsertableLiquityV2CollateralMeasurement {
    pub brand: String,
    pub address: Address,
    pub minted_debt: f64,
    pub stablity_pool_debt: f64,
}

impl Db {
    pub async fn insert_liquity_v2_collateral_measurements(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        measured_at: NaiveDateTime,
        measurements: Vec<InsertableLiquityV2CollateralMeasurement>,
    ) -> anyhow::Result<()> {
        let (brands, addresses, minted_debts, stability_pool_debts) = measurements
            .into_iter()
            .fold((vec![], vec![], vec![], vec![]), |mut acc, measurement| {
                acc.0.push(measurement.brand);
                acc.1.push(measurement.address);
                acc.2.push(measurement.minted_debt);
                acc.3.push(measurement.stablity_pool_debt);
                acc
            });

        self.0
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO liquity_v2_measurements(chain_type, chain_id, measured_at, brand, address, minted_debts, stability_pool_debt)
                SELECT $1, $2, $3, brand, address, minted_debts, stability_pool_debt
                FROM UNNEST ($4::VARCHAR[], $5::BYTEA[], $6::DOUBLE PRECISION[], $7::DOUBLE PRECISION[])
                AS t(brand, address, minted_debts, stability_pool_debt)",
                &[&chain_type, &chain_id, &measured_at, &brands, &addresses, &minted_debts, &stability_pool_debts],
            )
            .in_current_span()
            .await?;

        Ok(())
    }

    pub async fn get_average_liquity_v2_collateral_measurements_in_range(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        brand: String,
        address: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Option<(f64, f64)>> {
        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT
                    AVG(minted_debt) AS average_minted_debt,
                    AVG(stability_pool_debt) AS average_stability_pool_debt
                FROM liquity_v2_measurements
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND brand = $3
                    AND collateral_address = $4
                    AND measured_at BETWEEN $5 AND $6",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&brand, Type::VARCHAR),
                    (&address, Type::BYTEA),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .in_current_span()
            .await?;

        Ok(if let Some(row) = rows.first() {
            Some((
                row.try_get("average_minted_debt")?,
                row.try_get("average_stability_pool_debt")?,
            ))
        } else {
            None
        })
    }
}
