use alloy::primitives::{B256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address,
    amm_pool_id::AmmPoolId,
    positions::{ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions},
};
use serde::Serialize;

use crate::{
    svm_indexer::orca::OrcaSvmIndexerClient,
    traits::{
        Update,
        amm::concentrated_liquidity::{
            ConcentratedAmmPoolUpdateEvent, ConcentratedLiquidityAmmPool,
            ConcentratedLiquidityProcessableAmmDataSource, TokenAddressWithDecimals,
        },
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
impl ConcentratedLiquidityProcessableAmmDataSource for OrcaSvmIndexerClient {
    async fn pool_ready(
        &self,
        pool_id: AmmPoolId,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<bool> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT last_success_timestamp
                FROM indexing_checkpoints
                WHERE chain_id = $1 AND pool = $2",
                &[&self.chain_id, &pool_id],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch checkpoint for pool {pool_id} in chain {}",
                    self.chain_id
                )
            })?;
        let Some(row) = row else {
            return Ok(false);
        };
        let last_success: NaiveDateTime = row.try_get("last_success_timestamp")?;
        Ok(last_success >= timestamp)
    }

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
            anyhow::bail!("Orca indexer register call failed: status={status}, body={body}");
        }
        Ok(())
    }

    async fn fetch_concentrated_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityAmmPool> {
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT
                    t0.address AS t0_address,
                    t0.decimals AS t0_decimals,
                    t1.address AS t1_address,
                    t1.decimals AS t1_decimals,
                    pv.tick,
                    pv.sqrt_price
                FROM pool_versions pv
                    JOIN pools p ON p.chain_id = pv.chain_id AND p.id = pv.pool_id
                    JOIN tokens t0 ON t0.chain_id = p.chain_id AND t0.address = p.token_a
                    JOIN tokens t1 ON t1.chain_id = p.chain_id AND t1.address = p.token_b
                WHERE pv.chain_id = $1 AND pv.pool_id = $2 AND pv.slot <= $3
                ORDER BY pv.slot DESC
                LIMIT 1",
                &[&self.chain_id, &pool_id, &block_number],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch concentrated pool in chain {} at slot {block_number}",
                    self.chain_id
                )
            })?;

        // Orca sqrt prices are Q64.64; the reward engine expects Q64.96.
        let sqrt_price_x64: U256 = row.try_get("sqrt_price")?;
        let sqrt_price_x96 = sqrt_price_x64 << 32;

        Ok(ConcentratedLiquidityAmmPool {
            token0: TokenAddressWithDecimals {
                address: row.try_get("t0_address")?,
                decimals: row.try_get("t0_decimals")?,
            },
            token1: TokenAddressWithDecimals {
                address: row.try_get("t1_address")?,
                decimals: row.try_get("t1_decimals")?,
            },
            tick: row.try_get("tick")?,
            sqrt_price_x96,
        })
    }

    async fn fetch_concentrated_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "SELECT DISTINCT ON (pv.position_id)
                    pv.position_id,
                    p.lower_tick,
                    p.upper_tick,
                    pv.owner,
                    pv.liquidity
                FROM position_versions pv
                    JOIN positions p ON p.chain_id = pv.chain_id
                        AND p.pool_id = pv.pool_id
                        AND p.id = pv.position_id
                WHERE pv.chain_id = $1 AND pv.pool_id = $2 AND pv.slot <= $3 AND pv.liquidity > 0
                ORDER BY pv.position_id, pv.slot DESC",
                &[&self.chain_id, &pool_id, &block_number],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch positions in chain {} at slot {block_number}",
                    self.chain_id
                )
            })?;

        let mut positions = ConcentratedAmmPoolLiquidityPositions::default();
        for row in rows {
            let id: Vec<u8> = row.try_get("position_id")?;
            let owner: Address = row.try_get("owner")?;
            positions.insert_base_position(ConcentratedAmmPoolLiquidityPosition {
                id: id.into(),
                owner,
                liquidity: row.try_get("liquidity")?,
                lower_tick: row.try_get("lower_tick")?,
                upper_tick: row.try_get("upper_tick")?,
                tokenized_vault_id: None,
            });
        }

        Ok(positions)
    }

    fn supports_fetch_concentrated_updates_in_range(&self) -> bool {
        false
    }

    async fn fetch_concentrated_updates_in_range(
        &self,
        _: AmmPoolId,
        _: NaiveDateTime,
        _: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>> {
        anyhow::bail!("Orca data source does not support real-time event processing")
    }
}
