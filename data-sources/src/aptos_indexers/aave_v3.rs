use std::collections::{HashMap, HashSet};

use alloy::primitives::U256;
use anyhow::Context;
use chrono::NaiveDateTime;
use deadpool_postgres::Pool;
use metrom_commons::{
    constants::U256_AAVE_V3_RAY,
    db::DbConnectError,
    types::{
        address::Address,
        positions::{BaseWeightedPosition, BaseWeightedPositions},
    },
};
use tokio_postgres::types::{ToSql, Type};
use tracing::Instrument;

use crate::{
    traits::{
        Update,
        aave_v3::{AaveV3Collateral, AaveV3DataSource, AaveV3UpdateEvent},
    },
    utils::SortableUpdate,
};

pub struct AaveV3AptosIndexerClient {
    chain_id: i32,
    pool: Pool,
}

impl AaveV3AptosIndexerClient {
    pub async fn new(
        chain_id: i32,
        connection_string: String,
        ca_certificate_path: Option<String>,
    ) -> Result<Self, DbConnectError> {
        Ok(Self {
            chain_id,
            pool: metrom_commons::db::connect(connection_string, ca_certificate_path, 1).await?,
        })
    }

    async fn fetch_positions_at_block(
        &self,
        block_number: i64,
        market: Address,
        collateral: Address,
        debt: bool,
    ) -> anyhow::Result<BaseWeightedPositions> {
        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT DISTINCT ON (pv.position_id)
                    pv.position_id,
                    p.account,
                    pv.balance
                FROM position_versions pv JOIN positions p
                    ON p.chain_id = pv.chain_id
                        AND p.id = pv.position_id
                WHERE pv.chain_id = $1
                    AND p.debt = $2
                    AND p.reserve_pool = $3
                    AND p.reserve_token = $4
                    AND pv.block_number <= $5
                ORDER BY pv.position_id, pv.block_number DESC",
                &[
                    (&self.chain_id, Type::INT4),
                    (&debt, Type::BOOL),
                    (&market, Type::BYTEA),
                    (&collateral, Type::BYTEA),
                    (&block_number, Type::INT8),
                ],
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch positions in chain with id {} at block {}",
                    self.chain_id, block_number
                )
            })?;

        let mut positions = vec![];
        for row in rows {
            let id: Vec<u8> = row.try_get("position_id")?;

            positions.push(BaseWeightedPosition {
                id: id.into(),
                owner: row.try_get("account")?,
                weight: row.try_get("balance")?,
                // no support for tokenized vaults
                tokenized_vault_id: None,
            });
        }

        Ok(positions.into())
    }

    async fn fetch_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        market: Address,
        collateral: Address,
        debt: bool,
    ) -> anyhow::Result<Vec<Update<AaveV3UpdateEvent>>> {
        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT
                    id,
                    position_id,
                    \"timestamp\",
                    account,
                    delta
                FROM liquidity_changes
                WHERE chain_id = $1
                    AND reserve_pool = $2
                    AND reserve_token = $3
                    AND debt = $4
                    AND \"timestamp\" > $5
                    AND \"timestamp\" <= $6",
                &[
                    (&self.chain_id, Type::INT4),
                    (&market, Type::BYTEA),
                    (&collateral, Type::BYTEA),
                    (&debt, Type::BOOL),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch liquidity updates in chain with id {} in range {} to {}",
                    self.chain_id, from, to
                )
            })?;

        let mut updates = vec![];
        for row in rows {
            let id: Vec<u8> = row.try_get("id")?;
            let position_id: Vec<u8> = row.try_get("position_id")?;

            updates.push(SortableUpdate::new(
                id.into(),
                Update {
                    timestamp: row.try_get("timestamp")?,
                    event: AaveV3UpdateEvent::LiquidityChange {
                        position_id: position_id.into(),
                        owner: row.try_get("account")?,
                        delta: row.try_get("delta")?,
                        debt,
                    },
                },
            )?);
        }

        updates.sort_by_key(|update| update.id);

        Ok(updates
            .into_iter()
            .map(|sortable| sortable.update)
            .collect())
    }
}

#[async_trait::async_trait]
impl AaveV3DataSource for AaveV3AptosIndexerClient {
    async fn fetch_supply_positions_at_block(
        &self,
        block_number: i64,
        market: Address,
        collateral: Address,
    ) -> anyhow::Result<BaseWeightedPositions> {
        self.fetch_positions_at_block(block_number, market, collateral, false)
            .await
    }

    async fn fetch_supply_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        market: Address,
        collateral: Address,
    ) -> anyhow::Result<Vec<Update<AaveV3UpdateEvent>>> {
        self.fetch_updates_in_range(from, to, market, collateral, false)
            .await
    }

    async fn fetch_debt_positions_at_block(
        &self,
        block_number: i64,
        market: Address,
        collateral: Address,
    ) -> anyhow::Result<BaseWeightedPositions> {
        self.fetch_positions_at_block(block_number, market, collateral, true)
            .await
    }

    async fn fetch_debt_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        market: Address,
        collateral: Address,
    ) -> anyhow::Result<Vec<Update<AaveV3UpdateEvent>>> {
        self.fetch_updates_in_range(from, to, market, collateral, true)
            .await
    }

    async fn fetch_net_positions_at_block(
        &self,
        block_number: i64,
        market: Address,
        collateral: Address,
    ) -> anyhow::Result<BaseWeightedPositions> {
        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "WITH snapshot AS (
                    SELECT DISTINCT ON (pv.position_id)
                        pv.position_id,
                        p.account,
                        pv.balance,
                        p.debt
                    FROM position_versions pv JOIN positions p
                        ON p.chain_id = pv.chain_id
                            AND p.id = pv.position_id
                    WHERE pv.chain_id = $1
                        AND p.reserve_pool = $2
                        AND p.reserve_token = $3
                        AND pv.block_number <= $4
                    ORDER BY pv.position_id, pv.block_number DESC
                )
                SELECT
                    s.account,
                    COALESCE(SUM(s.balance) FILTER (WHERE s.debt = FALSE), 0) -
                        COALESCE(SUM(s.balance) FILTER (WHERE s.debt = true), 0) AS net_balance
                FROM snapshot s
                GROUP BY s.account",
                &[
                    (&self.chain_id, Type::INT4),
                    (&market, Type::BYTEA),
                    (&collateral, Type::BYTEA),
                    (&block_number, Type::INT8),
                ],
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch positions in chain with id {} at block {}",
                    self.chain_id, block_number
                )
            })?;

        let mut positions = vec![];
        for row in rows {
            let id: Vec<u8> = row.try_get("account")?;

            positions.push(BaseWeightedPosition {
                id: id.into(),
                owner: row.try_get("account")?,
                weight: row.try_get("net_balance")?,
                // no support for tokenized vaults
                tokenized_vault_id: None,
            });
        }

        Ok(positions.into())
    }

    async fn fetch_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        market: Address,
        collateral: Address,
    ) -> anyhow::Result<Vec<Update<AaveV3UpdateEvent>>> {
        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT
                    id,
                    position_id,
                    \"timestamp\",
                    account,
                    delta,
                    debt
                FROM liquidity_changes
                WHERE chain_id = $1
                    AND reserve_pool = $2
                    AND reserve_token = $3
                    AND timestamp > $4
                    AND timestamp <= $5",
                &[
                    (&self.chain_id, Type::INT4),
                    (&market, Type::BYTEA),
                    (&collateral, Type::BYTEA),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch liquidity updates in chain with id {} in range {} to {}",
                    self.chain_id, from, to
                )
            })?;

        let mut updates = vec![];
        for row in rows {
            let id: Vec<u8> = row.try_get("id")?;
            let position_id: Vec<u8> = row.try_get("position_id")?;

            updates.push(SortableUpdate::new(
                id.into(),
                Update {
                    timestamp: row.try_get("timestamp")?,
                    event: AaveV3UpdateEvent::LiquidityChange {
                        position_id: position_id.into(),
                        owner: row.try_get("account")?,
                        delta: row.try_get("delta")?,
                        debt: row.try_get("debt")?,
                    },
                },
            )?);
        }

        updates.sort_by_key(|update| update.id);

        Ok(updates
            .into_iter()
            .map(|sortable| sortable.update)
            .collect())
    }

    async fn fetch_collaterals(
        &self,
        market: Address,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, AaveV3Collateral>> {
        let addresses: Vec<Address> = addresses.into_iter().collect();

        let mut params: Vec<(&(dyn ToSql + Sync), Type)> =
            vec![(&self.chain_id, Type::INT4), (&market, Type::BYTEA)];
        let mut query: String = "SELECT DISTINCT ON (rv.reserve_token)
            t.address,
            t.name,
            t.symbol,
            t.decimals,
            rv.liquidity_index,
            rv.borrow_index,
            rv.supply,
            rv.debt
        FROM reserve_versions rv JOIN tokens t
            ON rv.chain_id = t.chain_id
                AND rv.reserve_token = t.address
        WHERE rv.chain_id = $1 AND rv.reserve_pool = $2"
            .into();

        if !addresses.is_empty() {
            params.push((&addresses, Type::BYTEA_ARRAY));
            query.push_str(&format!(" AND t.address = ANY(${}) ", params.len()));
        }

        query.push_str(" ORDER BY rv.reserve_token, rv.block_number DESC");

        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(&query, &params)
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch collaterals in chain with id {}",
                    self.chain_id
                )
            })?;

        let mut collaterals = HashMap::new();
        for row in rows {
            let address: Address = row.try_get("address")?;

            let liquidity_index: U256 = row.try_get("liquidity_index")?;
            let supply: U256 = row.try_get("supply")?;

            let borrow_index: U256 = row.try_get("borrow_index")?;
            let debt: U256 = row.try_get("debt")?;

            let supply = supply * liquidity_index / U256_AAVE_V3_RAY;
            let debt = debt * borrow_index / U256_AAVE_V3_RAY;

            collaterals.insert(
                address,
                AaveV3Collateral {
                    name: row.try_get("name")?,
                    symbol: row.try_get("symbol")?,
                    decimals: row.try_get("decimals")?,
                    supply,
                    debt,
                },
            );
        }

        Ok(collaterals)
    }
}
