use chrono::NaiveDateTime;
use metrom_commons::types::{address::Address, chain_type::ChainType};
use tokio_postgres::types::Type;

use super::Db;

pub struct InsertableAaveV3CollateralMeasurement {
    pub brand: String,
    pub market: Address,
    pub collateral: Address,
    pub usd_supply: f64,
    pub usd_debt: f64,
}

pub struct AaveV3CollateralMeasurement {
    pub usd_supply: f64,
    pub usd_debt: f64,
}

pub struct InsertableAaveV3UsdNetSupplyMeasurement {
    pub brand: String,
    pub market: Address,
    pub collateral: Address,
    pub blacklisted_cross_borrow_collaterals: Vec<Address>,
    pub usd_net_supply: f64,
}

pub struct InsertableOdysseyStrategyAssetMeasurement {
    pub brand: String,
    pub strategy_id: i32,
    pub asset: Address,
    pub usd_total_deposited: f64,
    pub usd_total_allocated: f64,
}

pub struct OdysseyStrategyAssetMeasurement {
    pub usd_total_deposited: f64,
    pub usd_total_allocated: f64,
}

impl Db {
    pub async fn insert_aave_v3_collateral_measurements(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        measured_at: NaiveDateTime,
        measurements: Vec<InsertableAaveV3CollateralMeasurement>,
    ) -> anyhow::Result<()> {
        let (brands, markets, collaterals, usd_supplies, usd_debts) =
            measurements.into_iter().fold(
                (vec![], vec![], vec![], vec![], vec![]),
                |mut acc, measurement| {
                    acc.0.push(measurement.brand);
                    acc.1.push(measurement.market);
                    acc.2.push(measurement.collateral);
                    acc.3.push(measurement.usd_supply);
                    acc.4.push(measurement.usd_debt);
                    acc
                },
            );

        self.0
            .get()
            .await?
            .execute(
                "INSERT INTO aave_v3_collateral_measurements(chain_type, chain_id, measured_at, brand, market, collateral, supply, debt)
                SELECT $1, $2, $3, brand, market, collateral, supply, debt
                FROM UNNEST ($4::VARCHAR[], $5::BYTEA[], $6::BYTEA[], $7::DOUBLE PRECISION[], $8::DOUBLE PRECISION[])
                AS t(brand, market, collateral, supply, debt)",
                &[&chain_type, &chain_id, &measured_at, &brands, &markets, &collaterals, &usd_supplies, &usd_debts],
            )
            .await?;

        Ok(())
    }

    pub async fn insert_aave_v3_usd_net_supply_measurements(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        measured_at: NaiveDateTime,
        measurements: Vec<InsertableAaveV3UsdNetSupplyMeasurement>,
    ) -> anyhow::Result<()> {
        let mut connection = self.0.get().await?;
        let transaction = connection.transaction().await?;

        for measurement in measurements {
            transaction
                .execute(
                    "INSERT INTO aave_v3_usd_net_supply_measurements(
                        chain_type,
                        chain_id,
                        measured_at,
                        brand,
                        market,
                        collateral,
                        blacklisted_cross_borrow_collaterals,
                        usd_net_supply
                    ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
                    &[
                        &chain_type,
                        &chain_id,
                        &measured_at,
                        &measurement.brand,
                        &measurement.market,
                        &measurement.collateral,
                        &measurement.blacklisted_cross_borrow_collaterals,
                        &measurement.usd_net_supply,
                    ],
                )
                .await?;
        }

        transaction.commit().await?;

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn get_average_aave_v3_collateral_measurement_in_range(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        brand: String,
        market: Address,
        collateral: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Option<AaveV3CollateralMeasurement>> {
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT
                    AVG(supply) AS average_supply,
                    AVG(debt) AS average_debt
                FROM aave_v3_collateral_measurements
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
            Some(AaveV3CollateralMeasurement {
                usd_supply: row.try_get("average_supply")?,
                usd_debt: row.try_get("average_debt")?,
            })
        } else {
            None
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn get_average_aave_v3_usd_net_supply_measurement_in_range(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        brand: String,
        market: Address,
        collateral: Address,
        blacklisted_cross_borrow_collaterals: Vec<Address>,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Option<f64>> {
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT
                    AVG(usd_net_supply) AS average_usd_net_supply
                FROM aave_v3_usd_net_supply_measurements
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND brand = $3
                    AND market = $4
                    AND collateral = $5
                    AND blacklisted_cross_borrow_collaterals @> $6::BYTEA[]
                    AND blacklisted_cross_borrow_collaterals <@ $6::BYTEA[]
                    AND measured_at BETWEEN $7 AND $8",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&brand, Type::VARCHAR),
                    (&market, Type::BYTEA),
                    (&collateral, Type::BYTEA),
                    (&blacklisted_cross_borrow_collaterals, Type::BYTEA_ARRAY),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .await?;

        Ok(if let Some(row) = rows.first() {
            row.try_get("average_usd_net_supply")?
        } else {
            None
        })
    }

    pub async fn insert_odyssey_strategy_asset_measurements(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        measured_at: NaiveDateTime,
        measurements: Vec<InsertableOdysseyStrategyAssetMeasurement>,
    ) -> anyhow::Result<()> {
        #[derive(Default)]
        struct Params {
            brands: Vec<String>,
            strategy_ids: Vec<i32>,
            assets: Vec<Address>,
            usd_total_deposited: Vec<f64>,
            usd_total_allocated: Vec<f64>,
        }

        let mut params = Params::default();
        for measurement in measurements {
            params.brands.push(measurement.brand);
            params.strategy_ids.push(measurement.strategy_id);
            params.assets.push(measurement.asset);
            params
                .usd_total_deposited
                .push(measurement.usd_total_deposited);
            params
                .usd_total_allocated
                .push(measurement.usd_total_allocated);
        }

        self.0
            .get()
            .await?
            .execute(
                "INSERT INTO odyssey_strategy_asset_measurements(
                        chain_type,
                        chain_id,
                        measured_at,
                        brand,
                        strategy_id,
                        asset,
                        usd_total_deposited,
                        usd_total_allocated
                    )
                    SELECT
                        $1,
                        $2,
                        $3,
                        brand,
                        strategy_id,
                        asset,
                        usd_total_deposited,                        
                        usd_total_allocated
                    FROM UNNEST (
                        $4::VARCHAR[],
                        $5::INTEGER[],
                        $6::BYTEA[],
                        $7::DOUBLE PRECISION[],
                        $8::DOUBLE PRECISION[]
                    )
                    AS t(
                        brand,
                        strategy_id,
                        asset,
                        usd_total_deposited,
                        usd_total_allocated
                    )",
                &[
                    &chain_type,
                    &chain_id,
                    &measured_at,
                    &params.brands,
                    &params.strategy_ids,
                    &params.assets,
                    &params.usd_total_deposited,
                    &params.usd_total_allocated,
                ],
            )
            .await?;

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn get_average_odyssey_strategy_asset_measurement_in_range(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        brand: String,
        strategy_id: i32,
        asset: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Option<OdysseyStrategyAssetMeasurement>> {
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT
                    AVG(usd_total_deposited) AS average_usd_total_deposited,
                    AVG(usd_total_allocated) AS average_usd_total_allocated
                FROM odyssey_strategy_asset_measurements
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND brand = $3
                    AND strategy_id = $4
                    AND asset = $5
                    AND measured_at BETWEEN $6 AND $7",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&brand, Type::VARCHAR),
                    (&strategy_id, Type::INT4),
                    (&asset, Type::BYTEA),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .await?;

        Ok(if let Some(row) = rows.first() {
            Some(OdysseyStrategyAssetMeasurement {
                usd_total_deposited: row.try_get("average_usd_total_deposited")?,
                usd_total_allocated: row.try_get("average_usd_total_allocated")?,
            })
        } else {
            None
        })
    }
}
