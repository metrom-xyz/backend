use std::collections::{HashMap, HashSet};

use alloy::primitives::U256;
use anyhow::{Context, Result};
use chrono::NaiveDateTime;
use diesel::{
    deserialize::QueryableByName,
    sql_query,
    sql_types::{BigInt, Bool, Bytea, Double, Integer, Nullable, Numeric, Timestamp},
};
use diesel_async::RunQueryDsl;
use metrom_commons::types::{
    address::Address,
    serde::{SerdeI256, SerdeU256},
};
use sui_indexer_alt_framework::postgres::{Connection, Db as PgDb};

pub struct TokenSnapshot {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
}

pub struct PositionSnapshot {
    pub id: Address,
    pub lower_tick: i32,
    pub upper_tick: i32,
    pub owner: Option<Address>,
    pub liquidity: SerdeU256,
}

pub struct PoolSnapshot {
    pub id: Address,
    pub token_a: TokenSnapshot,
    pub token_b: TokenSnapshot,
    pub fee_rate: i32,
    pub tick_spacing: i32,
    pub snapshot_checkpoint: i64,
    pub tick: i32,
    pub sqrt_price: SerdeU256,
    pub positions: Vec<PositionSnapshot>,
}

#[derive(Clone)]
pub struct Db {
    inner: PgDb,
}

#[derive(QueryableByName)]
struct PoolIdRow {
    #[diesel(sql_type = Bytea)]
    pool_id: Address,
}

#[derive(QueryableByName)]
struct FloorRow {
    #[diesel(sql_type = Bytea)]
    id: Address,
    #[diesel(sql_type = BigInt)]
    snapshot_checkpoint: i64,
}

#[derive(QueryableByName)]
struct ExistsRow {
    #[diesel(sql_type = Bool)]
    present: bool,
}

#[derive(QueryableByName)]
pub struct ResolvablePosition {
    #[diesel(sql_type = Bytea)]
    pub pool_id: Address,
    #[diesel(sql_type = Bytea)]
    pub id: Address,
    #[diesel(sql_type = Nullable<Bytea>)]
    pub owner: Option<Address>,
}

impl Db {
    pub fn new(inner: PgDb) -> Self {
        Self { inner }
    }

    pub async fn upsert_indexing_task(
        &self,
        chain_id: i32,
        pool: Address,
        campaign_id: Address,
        from_time: NaiveDateTime,
        to_time: NaiveDateTime,
    ) -> Result<()> {
        let mut conn = self.inner.connect().await?;
        sql_query(
            "INSERT INTO indexing_tasks(chain_id, pool_id, campaign_id, from_time, to_time)
            VALUES ($1, $2, $3, $4, $5)
            ON CONFLICT (chain_id, pool_id, campaign_id) DO UPDATE SET
                from_time = EXCLUDED.from_time,
                to_time = EXCLUDED.to_time",
        )
        .bind::<Integer, _>(chain_id)
        .bind::<Bytea, _>(pool)
        .bind::<Bytea, _>(campaign_id)
        .bind::<Timestamp, _>(from_time)
        .bind::<Timestamp, _>(to_time)
        .execute(&mut conn)
        .await
        .context("Could not upsert indexing task")?;
        Ok(())
    }

    pub async fn pools_needing_bootstrap(
        &self,
        chain_id: i32,
        lead_seconds: f64,
        cooldown_seconds: f64,
    ) -> Result<Vec<Address>> {
        let mut conn = self.inner.connect().await?;
        let rows: Vec<PoolIdRow> = sql_query(
            "SELECT DISTINCT t.pool_id FROM indexing_tasks t
            LEFT JOIN pools p ON p.chain_id = t.chain_id AND p.id = t.pool_id
            WHERE t.chain_id = $1
                AND t.to_time > now() - make_interval(secs => $3)
                AND t.from_time <= now() + make_interval(secs => $2)
                AND p.id IS NULL",
        )
        .bind::<Integer, _>(chain_id)
        .bind::<Double, _>(lead_seconds)
        .bind::<Double, _>(cooldown_seconds)
        .load(&mut conn)
        .await
        .context("Could not load pools needing bootstrap")?;
        Ok(rows.into_iter().map(|row| row.pool_id).collect())
    }

    pub async fn active_pools(
        &self,
        chain_id: i32,
        lead_seconds: f64,
        cooldown_seconds: f64,
    ) -> Result<HashSet<Address>> {
        let mut conn = self.inner.connect().await?;
        let rows: Vec<PoolIdRow> = sql_query(
            "SELECT DISTINCT t.pool_id FROM indexing_tasks t
            JOIN pools p ON p.chain_id = t.chain_id AND p.id = t.pool_id
            WHERE t.chain_id = $1
                AND t.to_time > now() - make_interval(secs => $3)
                AND t.from_time <= now() + make_interval(secs => $2)",
        )
        .bind::<Integer, _>(chain_id)
        .bind::<Double, _>(lead_seconds)
        .bind::<Double, _>(cooldown_seconds)
        .load(&mut conn)
        .await
        .context("Could not load active pools")?;
        Ok(rows.into_iter().map(|row| row.pool_id).collect())
    }

    pub async fn snapshot_floors(&self, chain_id: i32) -> Result<HashMap<Address, i64>> {
        let mut conn = self.inner.connect().await?;
        let rows: Vec<FloorRow> =
            sql_query("SELECT id, snapshot_checkpoint FROM pools WHERE chain_id = $1")
                .bind::<Integer, _>(chain_id)
                .load(&mut conn)
                .await
                .context("Could not load snapshot floors")?;
        Ok(rows
            .into_iter()
            .map(|row| (row.id, row.snapshot_checkpoint))
            .collect())
    }

    pub async fn resolvable_positions(
        &self,
        chain_id: i32,
        lead_seconds: f64,
        cooldown_seconds: f64,
    ) -> Result<Vec<ResolvablePosition>> {
        let mut conn = self.inner.connect().await?;
        sql_query(
            "SELECT DISTINCT p.pool_id, p.id, p.owner FROM positions p
            JOIN indexing_tasks t ON t.chain_id = p.chain_id AND t.pool_id = p.pool_id
            WHERE p.chain_id = $1
                AND t.to_time > now() - make_interval(secs => $3)
                AND t.from_time <= now() + make_interval(secs => $2)",
        )
        .bind::<Integer, _>(chain_id)
        .bind::<Double, _>(lead_seconds)
        .bind::<Double, _>(cooldown_seconds)
        .load(&mut conn)
        .await
        .context("Could not load resolvable positions")
    }

    pub async fn set_position_owner(
        &self,
        chain_id: i32,
        pool_id: Address,
        id: Address,
        owner: Address,
    ) -> Result<()> {
        let mut conn = self.inner.connect().await?;
        sql_query(
            "UPDATE positions SET owner = $4 WHERE chain_id = $1 AND pool_id = $2 AND id = $3",
        )
        .bind::<Integer, _>(chain_id)
        .bind::<Bytea, _>(pool_id)
        .bind::<Bytea, _>(id)
        .bind::<Bytea, _>(owner)
        .execute(&mut conn)
        .await
        .context("Could not update position owner")?;
        Ok(())
    }

    pub async fn save_pool_snapshot(&self, chain_id: i32, snapshot: PoolSnapshot) -> Result<()> {
        let mut conn = self.inner.connect().await?;

        for token in [&snapshot.token_a, &snapshot.token_b] {
            sql_query(
                "INSERT INTO tokens(chain_id, address, decimals, symbol, name)
                VALUES ($1, $2, $3, $4, $5)
                ON CONFLICT (chain_id, address) DO NOTHING",
            )
            .bind::<Integer, _>(chain_id)
            .bind::<Bytea, _>(token.address)
            .bind::<Integer, _>(token.decimals)
            .bind::<diesel::sql_types::Text, _>(&token.symbol)
            .bind::<diesel::sql_types::Text, _>(&token.name)
            .execute(&mut conn)
            .await
            .context("Could not insert token")?;
        }

        for position in &snapshot.positions {
            sql_query(
                "INSERT INTO positions(chain_id, pool_id, id, lower_tick, upper_tick, owner, liquidity)
                VALUES ($1, $2, $3, $4, $5, $6, $7)
                ON CONFLICT (chain_id, pool_id, id) DO NOTHING",
            )
            .bind::<Integer, _>(chain_id)
            .bind::<Bytea, _>(snapshot.id)
            .bind::<Bytea, _>(position.id)
            .bind::<Integer, _>(position.lower_tick)
            .bind::<Integer, _>(position.upper_tick)
            .bind::<diesel::sql_types::Nullable<Bytea>, _>(position.owner)
            .bind::<Numeric, _>(position.liquidity)
            .execute(&mut conn)
            .await
            .context("Could not insert position")?;
        }

        sql_query(
            "INSERT INTO pools(
                chain_id, id, token_a, token_b, fee_rate, tick_spacing,
                snapshot_checkpoint, tick, sqrt_price
            ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
            ON CONFLICT (chain_id, id) DO NOTHING",
        )
        .bind::<Integer, _>(chain_id)
        .bind::<Bytea, _>(snapshot.id)
        .bind::<Bytea, _>(snapshot.token_a.address)
        .bind::<Bytea, _>(snapshot.token_b.address)
        .bind::<Integer, _>(snapshot.fee_rate)
        .bind::<Integer, _>(snapshot.tick_spacing)
        .bind::<BigInt, _>(snapshot.snapshot_checkpoint)
        .bind::<Integer, _>(snapshot.tick)
        .bind::<Numeric, _>(snapshot.sqrt_price)
        .execute(&mut conn)
        .await
        .context("Could not insert pool")?;

        Ok(())
    }

    pub async fn has_indexing_state(&self, chain_id: i32) -> Result<bool> {
        let mut conn = self.inner.connect().await?;
        let row: ExistsRow =
            sql_query("SELECT EXISTS(SELECT 1 FROM pools WHERE chain_id = $1) AS present")
                .bind::<Integer, _>(chain_id)
                .get_result(&mut conn)
                .await
                .context("Could not check for leftover indexing state")?;
        Ok(row.present)
    }

    /// Wipes all indexed state for the chain and drops the pipeline watermark, so
    /// the next session starts from a brand-new snapshot instead of resuming the
    /// previous campaign's watermark. Only safe to call while no cluster is running.
    pub async fn reset_indexing_state(&self, chain_id: i32) -> Result<()> {
        let mut conn = self.inner.connect().await?;
        for statement in [
            "DELETE FROM positions WHERE chain_id = $1",
            "DELETE FROM liquidity_events WHERE chain_id = $1",
            "DELETE FROM swap_events WHERE chain_id = $1",
            "DELETE FROM pools WHERE chain_id = $1",
        ] {
            sql_query(statement)
                .bind::<Integer, _>(chain_id)
                .execute(&mut conn)
                .await
                .with_context(|| format!("Could not reset indexing state ({statement})"))?;
        }
        sql_query("DELETE FROM watermarks WHERE pipeline = 'sui_cetus'")
            .execute(&mut conn)
            .await
            .context("Could not reset pipeline watermark")?;
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn insert_liquidity_event(
    conn: &mut Connection<'_>,
    chain_id: i32,
    pool_id: Address,
    position_id: Address,
    event_id: Vec<u8>,
    timestamp: NaiveDateTime,
    lower_tick: i32,
    upper_tick: i32,
    liquidity_delta: SerdeI256,
    after_liquidity: SerdeU256,
) -> Result<()> {
    sql_query(
        "INSERT INTO liquidity_events(
            chain_id, pool_id, position_id, event_id, event_timestamp,
            lower_tick, upper_tick, liquidity_delta, after_liquidity
        ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
        ON CONFLICT (chain_id, pool_id, event_id) DO NOTHING",
    )
    .bind::<Integer, _>(chain_id)
    .bind::<Bytea, _>(pool_id)
    .bind::<Bytea, _>(position_id)
    .bind::<Bytea, _>(event_id)
    .bind::<Timestamp, _>(timestamp)
    .bind::<Integer, _>(lower_tick)
    .bind::<Integer, _>(upper_tick)
    .bind::<Numeric, _>(liquidity_delta)
    .bind::<Numeric, _>(after_liquidity)
    .execute(conn)
    .await
    .context("Could not insert liquidity event")?;
    Ok(())
}

pub async fn insert_position_from_event(
    conn: &mut Connection<'_>,
    chain_id: i32,
    pool_id: Address,
    position_id: Address,
    lower_tick: i32,
    upper_tick: i32,
    owner: Address,
) -> Result<()> {
    sql_query(
        "INSERT INTO positions(
            chain_id, pool_id, id, lower_tick, upper_tick, owner, liquidity
        ) VALUES ($1, $2, $3, $4, $5, $6, $7)
        ON CONFLICT (chain_id, pool_id, id) DO NOTHING",
    )
    .bind::<Integer, _>(chain_id)
    .bind::<Bytea, _>(pool_id)
    .bind::<Bytea, _>(position_id)
    .bind::<Integer, _>(lower_tick)
    .bind::<Integer, _>(upper_tick)
    .bind::<Bytea, _>(owner)
    .bind::<Numeric, _>(SerdeU256(U256::ZERO))
    .execute(conn)
    .await
    .context("Could not insert position from event")?;
    Ok(())
}

pub async fn insert_swap_event(
    conn: &mut Connection<'_>,
    chain_id: i32,
    pool_id: Address,
    event_id: Vec<u8>,
    timestamp: NaiveDateTime,
    after_sqrt_price: SerdeU256,
) -> Result<()> {
    sql_query(
        "INSERT INTO swap_events(
            chain_id, pool_id, event_id, event_timestamp, after_sqrt_price
        ) VALUES ($1, $2, $3, $4, $5)
        ON CONFLICT (chain_id, pool_id, event_id) DO NOTHING",
    )
    .bind::<Integer, _>(chain_id)
    .bind::<Bytea, _>(pool_id)
    .bind::<Bytea, _>(event_id)
    .bind::<Timestamp, _>(timestamp)
    .bind::<Numeric, _>(after_sqrt_price)
    .execute(conn)
    .await
    .context("Could not insert swap event")?;
    Ok(())
}
