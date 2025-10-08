use chrono::NaiveDateTime;
use metrom_commons::types::{address::Address, chain_type::ChainType};
use tokio_postgres::types::Type;

use super::Db;

pub struct InsertableAaveV3CollateralMeasurement {
    pub brand: String,
    pub market: Address,
    pub collateral: Address,
    pub supply: f64,
    pub net_supply: f64,
    pub debt: f64,
}

impl Db {
    pub async fn insert_aave_v3_collateral_measurements(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        measured_at: NaiveDateTime,
        measurements: Vec<InsertableAaveV3CollateralMeasurement>,
    ) -> anyhow::Result<()> {
        let (brands, markets, collaterals, supplies, net_supplies, debts) =
            measurements.into_iter().fold(
                (vec![], vec![], vec![], vec![], vec![], vec![]),
                |mut acc, measurement| {
                    acc.0.push(measurement.brand);
                    acc.1.push(measurement.market);
                    acc.2.push(measurement.collateral);
                    acc.3.push(measurement.supply);
                    acc.4.push(measurement.net_supply);
                    acc.5.push(measurement.debt);
                    acc
                },
            );

        self.0
            .get()
            .await?
            .execute(
                "INSERT INTO aave_v3_measurements(chain_type, chain_id, measured_at, brand, market, collateral, supply, net_supply, debt)
                SELECT $1, $2, $3, brand, market, collateral, supply, net_supply, debt
                FROM UNNEST ($4::VARCHAR[], $5::BYTEA[], $6::BYTEA[], $7::DOUBLE PRECISION[], $8::DOUBLE PRECISION[], $9::DOUBLE PRECISION[])
                AS t(brand, market, collateral, supply, net_supply, debt)",
                &[&chain_type, &chain_id, &measured_at, &brands, &markets, &collaterals, &supplies, &net_supplies, &debts],
            )
            .await?;

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn get_average_aave_v3_collateral_measurements_in_range(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        brand: String,
        market: Address,
        collateral: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Option<(f64, f64, f64)>> {
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT
                    AVG(supply) AS average_supply,
                    AVG(net_supply) AS average_net_supply,
                    AVG(debt) AS average_debt
                FROM aave_v3_measurements
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND brand = $3
                    AND market = $4
                    AND collateral = $5
                    AND measured_at BETWEEN $6 AND $7",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&brand, Type::VARCHAR),
                    (&market, Type::BYTEA),
                    (&collateral, Type::BYTEA),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .await?;

        Ok(if let Some(row) = rows.first() {
            Some((
                row.try_get("average_supply")?,
                row.try_get("average_net_supply")?,
                row.try_get("average_debt")?,
            ))
        } else {
            None
        })
    }
}
