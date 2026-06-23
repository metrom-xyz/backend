use std::collections::HashMap;

use alloy::primitives::{B256, Bytes, I256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::{
    types::{
        address::Address,
        amm_pool_id::AmmPoolId,
        positions::{ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions},
    },
    utils::tick_at_sqrt_price_x96,
};
use serde::Serialize;

use crate::{
    sui_indexer::cetus::CetusSuiIndexerClient,
    traits::{
        DataSource, Update, amm::concentrated_liquidity::{
            ConcentratedAmmPoolUpdateEvent, ConcentratedLiquidityAmmPool,
            ConcentratedLiquidityProcessableAmmDataSource, TokenAddressWithDecimals,
        }
    },
};

#[derive(Serialize)]
struct RegisterPayload {
    chain_id: i32,
    pool: AmmPoolId,
    campaign_id: B256,
    from_time: NaiveDateTime,
    to_time: NaiveDateTime,
}

#[async_trait::async_trait]
impl ConcentratedLiquidityProcessableAmmDataSource for CetusSuiIndexerClient {
    fn supports_jit_indexing(&self) -> bool {
        true
    }

    async fn register_jit_indexing_task(
        &self,
        pool_id: AmmPoolId,
        campaign_id: B256,
        from_time: NaiveDateTime,
        to_time: NaiveDateTime,
    ) -> anyhow::Result<()> {
        let url = format!("{}/v1/register", self.indexer_endpoint);
        let payload = RegisterPayload {
            chain_id: self.chain_id,
            pool: pool_id,
            campaign_id,
            from_time,
            to_time,
        };
        let response = self
            .http
            .post(&url)
            .json(&payload)
            .send()
            .await
            .with_context(|| format!("Could not POST {url}"))?;
        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            anyhow::bail!("Cetus indexer register call failed: status={status}, body={body}");
        }
        Ok(())
    }

    async fn fetch_concentrated_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityAmmPool> {
        let connection = self.pool.get().await?;
        let row = connection
            .query_one(
                "SELECT
                    t0.address AS t0_address,
                    t0.decimals AS t0_decimals,
                    t1.address AS t1_address,
                    t1.decimals AS t1_decimals,
                    p.tick,
                    p.sqrt_price,
                    p.snapshot_checkpoint
                FROM pools p
                    JOIN tokens t0 ON t0.chain_id = p.chain_id AND t0.address = p.token_a
                    JOIN tokens t1 ON t1.chain_id = p.chain_id AND t1.address = p.token_b
                WHERE p.chain_id = $1 AND p.id = $2",
                &[&self.chain_id, &pool_id],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch concentrated pool {pool_id} in chain {}",
                    self.chain_id
                )
            })?;

        let snapshot_checkpoint: i64 = row.try_get("snapshot_checkpoint")?;
        if block_number < snapshot_checkpoint {
            anyhow::bail!(
                "Requested block {block_number} for pool {pool_id} is before its snapshot checkpoint {snapshot_checkpoint}"
            );
        }

        // Cetus sqrt prices are Q64.64; the reward engine expects Q64.96.
        let snapshot_sqrt_price_x64: U256 = row.try_get("sqrt_price")?;
        let snapshot_tick: i32 = row.try_get("tick")?;
        let (tick, sqrt_price_x96) = self
            .pool_state_through(pool_id, block_number, snapshot_tick, snapshot_sqrt_price_x64)
            .await?;

        Ok(ConcentratedLiquidityAmmPool {
            token0: TokenAddressWithDecimals {
                address: row.try_get("t0_address")?,
                decimals: row.try_get("t0_decimals")?,
            },
            token1: TokenAddressWithDecimals {
                address: row.try_get("t1_address")?,
                decimals: row.try_get("t1_decimals")?,
            },
            tick,
            sqrt_price_x96,
        })
    }

    async fn fetch_concentrated_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
        let snapshot_checkpoint = self.pool_snapshot_checkpoint(pool_id).await?;
        if block_number < snapshot_checkpoint {
            anyhow::bail!(
                "Requested block {block_number} for pool {pool_id} is before its snapshot checkpoint {snapshot_checkpoint}"
            );
        }

        let connection = self.pool.get().await?;

        let snapshot_rows = connection
            .query(
                "SELECT id, lower_tick, upper_tick, owner, liquidity
                FROM positions
                WHERE chain_id = $1 AND pool_id = $2",
                &[&self.chain_id, &pool_id],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch position snapshot for pool {pool_id} in chain {}",
                    self.chain_id
                )
            })?;

        // Bootstrap snapshot is the position state at the snapshot checkpoint; the
        // owner is only known for positions tracked there, so positions created
        // later (owner unknown) stay unattributable and are dropped below.
        struct Accumulated {
            lower_tick: i32,
            upper_tick: i32,
            owner: Option<Address>,
            liquidity: I256,
        }

        let mut accumulated: HashMap<Bytes, Accumulated> = HashMap::new();
        for row in snapshot_rows {
            let id: Vec<u8> = row.try_get("id")?;
            let liquidity: U256 = row.try_get("liquidity")?;
            accumulated.insert(
                id.into(),
                Accumulated {
                    lower_tick: row.try_get("lower_tick")?,
                    upper_tick: row.try_get("upper_tick")?,
                    owner: row.try_get("owner")?,
                    liquidity: I256::try_from(liquidity)?,
                },
            );
        }

        let event_id_bound = Self::checkpoint_event_id_bound(block_number);
        let event_rows = connection
            .query(
                "SELECT position_id, lower_tick, upper_tick, liquidity_delta
                FROM liquidity_events
                WHERE chain_id = $1 AND pool_id = $2 AND event_id < $3",
                &[&self.chain_id, &pool_id, &event_id_bound],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch liquidity events for pool {pool_id} through block {block_number}"
                )
            })?;

        for row in event_rows {
            let position_id: Vec<u8> = row.try_get("position_id")?;
            let delta: I256 = row.try_get("liquidity_delta")?;
            let lower_tick: i32 = row.try_get("lower_tick")?;
            let upper_tick: i32 = row.try_get("upper_tick")?;
            let entry = accumulated
                .entry(position_id.into())
                .or_insert(Accumulated {
                    lower_tick,
                    upper_tick,
                    owner: None,
                    liquidity: I256::ZERO,
                });
            entry.liquidity = entry.liquidity.checked_add(delta).with_context(|| {
                format!("Liquidity overflow replaying events for pool {pool_id}")
            })?;
        }

        let mut positions = ConcentratedAmmPoolLiquidityPositions::default();
        for (id, position) in accumulated {
            let Some(owner) = position.owner else {
                continue;
            };
            if position.liquidity <= I256::ZERO {
                continue;
            }
            positions.insert_base_position(ConcentratedAmmPoolLiquidityPosition {
                id,
                owner,
                liquidity: U256::try_from(position.liquidity)?,
                lower_tick: position.lower_tick,
                upper_tick: position.upper_tick,
                tokenized_vault_id: None,
            });
        }

        Ok(positions)
    }

    fn supports_fetch_concentrated_updates_in_range(&self) -> bool {
        true
    }

    async fn fetch_concentrated_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>> {
        if to <= from {
            anyhow::bail!("Invalid range given: to ({to}) is before or same as from ({from})");
        }

        let connection = self.pool.get().await?;

        let liquidity_rows = connection
            .query(
                "SELECT
                    le.position_id,
                    le.lower_tick,
                    le.upper_tick,
                    le.liquidity_delta,
                    le.event_id,
                    le.event_timestamp,
                    p.owner
                FROM liquidity_events le
                    LEFT JOIN positions p ON p.chain_id = le.chain_id
                        AND p.pool_id = le.pool_id
                        AND p.id = le.position_id
                WHERE le.chain_id = $1
                    AND le.pool_id = $2
                    AND le.event_timestamp > $3
                    AND le.event_timestamp <= $4",
                &[&self.chain_id, &pool_id, &from, &to],
            )
            .await
            .with_context(|| {
                format!("Could not fetch liquidity events for pool {pool_id} in range {from}..{to}")
            })?;

        let swap_rows = connection
            .query(
                "SELECT event_id, event_timestamp, after_sqrt_price
                FROM swap_events
                WHERE chain_id = $1
                    AND pool_id = $2
                    AND event_timestamp > $3
                    AND event_timestamp <= $4",
                &[&self.chain_id, &pool_id, &from, &to],
            )
            .await
            .with_context(|| {
                format!("Could not fetch swap events for pool {pool_id} in range {from}..{to}")
            })?;

        let mut updates = Vec::with_capacity(liquidity_rows.len() + swap_rows.len());

        for row in liquidity_rows {
            // A change on a position whose owner could not be resolved cannot be
            // attributed to anyone, so we skip it.
            let Some(owner): Option<Address> = row.try_get("owner")? else {
                continue;
            };
            let position_id: Vec<u8> = row.try_get("position_id")?;
            let event_id: Vec<u8> = row.try_get("event_id")?;
            let delta: I256 = row.try_get("liquidity_delta")?;

            updates.push(Update {
                id: event_id.into(),
                timestamp: row.try_get("event_timestamp")?,
                event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                    position_id: position_id.into(),
                    owner,
                    lower_tick: row.try_get("lower_tick")?,
                    upper_tick: row.try_get("upper_tick")?,
                    delta,
                    tokenized_vault_id: None,
                },
            });
        }

        for row in swap_rows {
            let event_id: Vec<u8> = row.try_get("event_id")?;
            let sqrt_price_x64: U256 = row.try_get("after_sqrt_price")?;
            let sqrt_price_x96 = sqrt_price_x64 << 32;

            updates.push(Update {
                id: event_id.into(),
                timestamp: row.try_get("event_timestamp")?,
                event: ConcentratedAmmPoolUpdateEvent::SwapChange {
                    tick: tick_at_sqrt_price_x96(sqrt_price_x96)?,
                    sqrt_price_x96,
                },
            });
        }

        updates.sort_by(|a, b| a.id.cmp(&b.id));

        Ok(updates)
    }

    async fn pool_ready(
        &self,
        _pool_id: AmmPoolId,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<bool> {
        self.ready(timestamp).await
    }
}
