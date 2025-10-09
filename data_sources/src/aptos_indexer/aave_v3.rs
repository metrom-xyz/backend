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
use tokio_postgres::types::Type;
use tracing::Instrument;

use crate::{
    aptos_indexer::utils::check_indexer_ready,
    traits::{
        DataSource, Update,
        aave_v3::{AaveV3Collateral, AaveV3DataSource, AaveV3UpdateEvent},
    },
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
            let position_id: Vec<u8> = row.try_get("position_id")?;

            updates.push(Update {
                timestamp: row.try_get("timestamp")?,
                event: AaveV3UpdateEvent::LiquidityChange {
                    position_id: position_id.into(),
                    owner: row.try_get("account")?,
                    delta: row.try_get("delta")?,
                    debt,
                },
            });
        }

        updates.sort_by_key(|update| update.timestamp);

        Ok(updates)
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

            positions.push(BaseWeightedPosition::new_maybe_negative(
                id.into(),
                row.try_get("account")?,
                row.try_get("net_balance")?,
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
            let position_id: Vec<u8> = row.try_get("position_id")?;

            updates.push(Update {
                timestamp: row.try_get("timestamp")?,
                event: AaveV3UpdateEvent::LiquidityChange {
                    position_id: position_id.into(),
                    owner: row.try_get("account")?,
                    delta: row.try_get("delta")?,
                    debt: row.try_get("debt")?,
                },
            });
        }

        updates.sort_by_key(|update| update.timestamp);

        Ok(updates)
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
            .in_current_span()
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
                    SELECT DISTINCT ON (pv.chain_id, pv.position_id)
                        pv.chain_id,
                        pv.position_id,
                        pv.balance
                    FROM position_versions pv
                    ORDER BY pv.chain_id, pv.position_id, pv.block_number DESC
                ),
                user_positions AS (
                    SELECT
                        p.account,
                        p.reserve_token,
                        p.debt,
                        lp.balance
                    FROM latest_positions lp
                        JOIN positions p ON p.chain_id = lp.chain_id
                            AND p.id = lp.position_id
                    WHERE p.chain_id = $1 AND p.reserve_pool = $2
                ),
                aggregated_user_positions AS (
                    SELECT
                        up.account,
                        up.reserve_token,
                        SUM(CASE WHEN up.debt = FALSE THEN up.balance ELSE 0 END) AS supply,
                        SUM(CASE WHEN up.debt = TRUE THEN up.balance ELSE 0 END) AS debt
                    FROM user_positions up
                    GROUP BY up.account, up.reserve_token
                ),
                net_supply_per_token AS (
                    SELECT
                        reserve_token,
                        SUM(supply - debt) AS net_supply
                    FROM aggregated_user_positions
                    WHERE (supply - debt) > 0
                    GROUP BY reserve_token
                )
                SELECT
                    t.address,
                    t.name,
                    t.symbol,
                    t.decimals,
                    lr.liquidity_index,
                    lr.borrow_index,
                    lr.supply,
                    lr.debt,
                    COALESCE(nsp.net_supply, 0) AS net_supply
                FROM latest_reserves lr JOIN tokens t
                    ON lr.reserve_token = t.address
                    AND t.chain_id = $1
                LEFT JOIN net_supply_per_token nsp ON nsp.reserve_token = lr.reserve_token
                WHERE (array_length($3::BYTEA[], 1) IS NULL OR t.address = ANY($3))
                ORDER BY lr.reserve_token;",
                &[
                    (&self.chain_id, Type::INT4),
                    (&market, Type::BYTEA),
                    (&addresses, Type::BYTEA_ARRAY),
                ],
            )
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
            let borrow_index: U256 = row.try_get("borrow_index")?;

            let supply: U256 = row.try_get("supply")?;
            let debt: U256 = row.try_get("debt")?;
            let net_supply: U256 = row.try_get("net_supply")?;

            let supply = supply * liquidity_index / U256_AAVE_V3_RAY;
            let debt = debt * borrow_index / U256_AAVE_V3_RAY;
            let net_supply = net_supply * liquidity_index / U256_AAVE_V3_RAY;

            collaterals.insert(
                address,
                AaveV3Collateral {
                    name: row.try_get("name")?,
                    symbol: row.try_get("symbol")?,
                    decimals: row.try_get("decimals")?,
                    supply,
                    net_supply,
                    debt,
                },
            );
        }

        Ok(collaterals)
    }
}
