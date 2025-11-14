use std::collections::{HashMap, HashSet};

use alloy::primitives::U256;
use anyhow::Context;
use chrono::NaiveDateTime;
use deadpool_postgres::Pool;
use metrom_commons::{
    constants::U256_RAY,
    db::DbConnectError,
    types::{
        address::Address,
        positions::{BaseWeightedPosition, BaseWeightedPositions},
    },
};
use tokio_postgres::types::{ToSql, Type};

use crate::{
    aptos_indexer::utils::check_indexer_ready,
    humanize_u256,
    traits::{
        DataSource, Update,
        aave_v3::{AaaveV3NetPosition, AaveV3Collateral, AaveV3DataSource, AaveV3UpdateEvent},
    },
    utils::sort_updates_by_id_asc,
};

pub struct AaveV3AptosIndexerClient {
    chain_id: i32,
    pool: Pool,
}

#[async_trait::async_trait]
impl DataSource for AaveV3AptosIndexerClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_indexer_ready(self.chain_id, &self.pool, timestamp).await
    }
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

            positions.push(BaseWeightedPosition::new_non_negative(
                id.into(),
                row.try_get("account")?,
                row.try_get("balance")?,
                None,
            ));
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

            updates.push(Update {
                id: id.into(),
                timestamp: row.try_get("timestamp")?,
                event: AaveV3UpdateEvent::LiquidityChange {
                    position_id: position_id.into(),
                    owner: row.try_get("account")?,
                    delta: row.try_get("delta")?,
                    debt,
                },
            });
        }

        Ok(sort_updates_by_id_asc(updates))
    }

    async fn fetch_net_positions(
        &self,
        block_number: Option<i64>,
        market: Address,
        collateral: Address,
        blacklisted_cross_borrow_collaterals: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, AaaveV3NetPosition>> {
        let blacklisted_cross_borrow_collaterals: Vec<Address> =
            blacklisted_cross_borrow_collaterals.into_iter().collect();

        let mut params: Vec<(&(dyn ToSql + Sync), Type)> = vec![
            (&self.chain_id, Type::INT4),
            (&market, Type::BYTEA),
            (&collateral, Type::BYTEA),
            (&blacklisted_cross_borrow_collaterals, Type::BYTEA_ARRAY),
        ];

        let snapshotted_positions_query = format!(
            "SELECT DISTINCT ON (pv.position_id)
                pv.position_id,
                p.account,
                p.reserve_token,
                p.debt,
                pv.balance
            FROM position_versions pv
                JOIN positions p ON p.chain_id = pv.chain_id
                    AND p.id = pv.position_id
            WHERE pv.chain_id = $1
                AND p.reserve_pool = $2{}
            ORDER BY pv.position_id, pv.block_number DESC",
            if block_number.is_some() {
                params.push((&block_number, Type::INT4));
                " AND p.block_number <= $5"
            } else {
                ""
            }
        );

        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                &format!(
                    "WITH snapshotted_positions AS ({}),
                    aggregated_positions AS (
                        SELECT
                            sp.account,
                            sp.reserve_token,
                            SUM(CASE WHEN sp.debt = FALSE THEN sp.balance ELSE 0 END) AS supply,
                            SUM(CASE WHEN sp.debt = TRUE THEN sp.balance ELSE 0 END) AS debt
                        FROM snapshotted_positions sp
                        GROUP BY sp.account, sp.reserve_token
                    ),
                    users_with_target_collateral AS (
                        SELECT DISTINCT ap.account
                        FROM aggregated_positions ap
                        WHERE ap.reserve_token = $3
                        AND ap.supply > 0
                    )
                    SELECT
                        ap.account,
                        ap.reserve_token AS token_address,
                        t.decimals AS token_decimals,
                        CASE WHEN ap.reserve_token = $3 THEN ap.supply ELSE 0::NUMERIC END AS supply,
                        CASE
                            WHEN ap.reserve_token = $3 OR ap.reserve_token = ANY($4::BYTEA[])
                            THEN ap.debt
                            ELSE 0::NUMERIC
                        END AS debt
                    FROM aggregated_positions ap
                        JOIN users_with_target_collateral uw
                        ON uw.account = ap.account
                    JOIN tokens t
                        ON t.address = ap.reserve_token
                        AND t.chain_id = $1
                    WHERE ap.reserve_token = $3
                    OR ap.reserve_token = ANY($4::BYTEA[])
                    ORDER BY ap.account, ap.reserve_token",
                    snapshotted_positions_query
                ),
                &params
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch net positions in chain with id {} at block {:?}",
                    self.chain_id, block_number
                )
            })?;

        let mut positions: HashMap<Address, AaaveV3NetPosition> = HashMap::new();
        for row in rows {
            let account: Address = row.try_get("account")?;
            let token_decimals: i32 = row.try_get("token_decimals")?;
            let supply: U256 = row.try_get("supply")?;
            let debt: U256 = row.try_get("debt")?;

            let position = positions.entry(account).or_default();

            if !supply.is_zero() {
                position.supply += humanize_u256(supply, token_decimals as u8)
                    .context("Could not humanize supplied amount")?;
            } else if !debt.is_zero() {
                let token_address: Address = row.try_get("token_address")?;
                *position.debts.entry(token_address).or_default() +=
                    humanize_u256(debt, token_decimals as u8)
                        .context("Could not humanize borrowed amount")?;
            }
        }

        Ok(positions)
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
        blacklisted_cross_borrow_collaterals: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, AaaveV3NetPosition>> {
        self.fetch_net_positions(
            Some(block_number),
            market,
            collateral,
            blacklisted_cross_borrow_collaterals,
        )
        .await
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

            updates.push(Update {
                id: id.into(),
                timestamp: row.try_get("timestamp")?,
                event: AaveV3UpdateEvent::LiquidityChange {
                    position_id: position_id.into(),
                    owner: row.try_get("account")?,
                    delta: row.try_get("delta")?,
                    debt: row.try_get("debt")?,
                },
            });
        }

        Ok(sort_updates_by_id_asc(updates))
    }

    async fn fetch_collaterals(
        &self,
        market: Address,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, AaveV3Collateral>> {
        let addresses: Vec<Address> = addresses.into_iter().collect();

        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "WITH latest_reserves AS (
                    SELECT DISTINCT ON (rv.reserve_token)
                        rv.reserve_token,
                        rv.liquidity_index,
                        rv.borrow_index,
                        rv.supply,
                        rv.debt
                    FROM reserve_versions rv
                    WHERE rv.chain_id = $1 AND rv.reserve_pool = $2
                    ORDER BY rv.reserve_token, rv.block_number DESC
                ),
                latest_positions AS (
                    SELECT DISTINCT ON (pv.position_id)
                        pv.position_id,
                        p.account,
                        p.reserve_token,
                        p.debt,
                        pv.balance
                    FROM position_versions pv
                        JOIN positions p ON p.chain_id = pv.chain_id
                            AND p.id = pv.position_id
                    WHERE pv.chain_id = $1 AND p.reserve_pool = $2
                    ORDER BY pv.position_id, pv.block_number DESC
                ),
                aggregated_user_positions AS (
                    SELECT
                        lp.account,
                        lp.reserve_token,
                        SUM(CASE WHEN lp.debt = FALSE THEN lp.balance ELSE 0 END) AS supply,
                        SUM(CASE WHEN lp.debt = TRUE THEN lp.balance ELSE 0 END) AS debt
                    FROM latest_positions lp
                    GROUP BY lp.account, lp.reserve_token
                )
                SELECT
                    t.address,
                    t.name,
                    t.symbol,
                    t.decimals,
                    lr.liquidity_index,
                    lr.borrow_index,
                    lr.supply,
                    lr.debt
                FROM latest_reserves lr JOIN tokens t
                    ON lr.reserve_token = t.address
                        AND t.chain_id = $1
                WHERE (array_length($3::BYTEA[], 1) IS NULL OR t.address = ANY($3))
                ORDER BY lr.reserve_token",
                &[
                    (&self.chain_id, Type::INT4),
                    (&market, Type::BYTEA),
                    (&addresses, Type::BYTEA_ARRAY),
                ],
            )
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
            let borrow_index: U256 = row.try_get("borrow_index")?;

            let supply: U256 = row.try_get("supply")?;
            let debt: U256 = row.try_get("debt")?;

            let supply = supply * liquidity_index / U256_RAY;
            let debt = debt * borrow_index / U256_RAY;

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

    async fn fetch_net_positions(
        &self,
        market: Address,
        collateral: Address,
        blacklisted_cross_borrow_collaterals: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, AaaveV3NetPosition>> {
        self.fetch_net_positions(
            None,
            market,
            collateral,
            blacklisted_cross_borrow_collaterals,
        )
        .await
    }
}
