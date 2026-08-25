use alloy::primitives::{B256, Bytes, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address,
    amm_pool_id::AmmPoolId,
    positions::{
        ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions,
        TokenizedVaultPosition,
    },
};
use serde::Serialize;

use crate::{
    hypersync_indexed_velodrome::HypersyncIndexedVelodromeClient,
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
    pool_address: AmmPoolId,
    campaign_id: B256,
    from_time: NaiveDateTime,
    to_time: NaiveDateTime,
}

#[async_trait::async_trait]
impl ConcentratedLiquidityProcessableAmmDataSource for HypersyncIndexedVelodromeClient {
    /// A registered, non-paused pool is enough to start processing: the
    /// checkpoint only tracks blocks, so coverage of the exact block being read
    /// is enforced by `enforce_indexed_through` in each at-block fetch.
    async fn pool_ready(&self, pool_id: AmmPoolId, _: NaiveDateTime) -> anyhow::Result<bool> {
        Ok(self
            .checkpoint(pool_id)
            .await?
            .is_some_and(|checkpoint| checkpoint.active))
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
            pool_address: pool_id,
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
            anyhow::bail!("Velodrome indexer register call failed: status={status}, body={body}");
        }
        Ok(())
    }

    async fn fetch_concentrated_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityAmmPool> {
        self.enforce_indexed_through(pool_id, block_number).await?;

        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT
                    t0.address AS token_0_address,
                    t0.decimals AS token_0_decimals,
                    t1.address AS token_1_address,
                    t1.decimals AS token_1_decimals,
                    pv.tick,
                    pv.sqrt_price_x96
                FROM pool_versions pv
                    JOIN pools p ON p.chain_id = pv.chain_id AND p.address = pv.pool_address
                    JOIN tokens t0 ON t0.chain_id = p.chain_id AND t0.address = p.token_0
                    JOIN tokens t1 ON t1.chain_id = p.chain_id AND t1.address = p.token_1
                WHERE pv.chain_id = $1 AND pv.pool_address = $2 AND pv.block_number <= $3
                ORDER BY pv.block_number DESC
                LIMIT 1",
                &[
                    &self.chain_id,
                    &pool_id,
                    &Self::block_number_param(block_number)?,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch concentrated pool {pool_id} on chain {} at block {block_number}",
                    self.chain_id
                )
            })?;

        Ok(ConcentratedLiquidityAmmPool {
            token0: TokenAddressWithDecimals {
                address: row.try_get("token_0_address")?,
                decimals: row.try_get("token_0_decimals")?,
            },
            token1: TokenAddressWithDecimals {
                address: row.try_get("token_1_address")?,
                decimals: row.try_get("token_1_decimals")?,
            },
            tick: row.try_get("tick")?,
            sqrt_price_x96: row.try_get("sqrt_price_x96")?,
        })
    }

    async fn fetch_concentrated_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
        self.enforce_indexed_through(pool_id, block_number).await?;

        let block_number_param = Self::block_number_param(block_number)?;
        let client = self.pool.get().await?;

        // Driving off the head table and picking each position's version with a
        // lateral keeps the work proportional to the pool's position count
        // instead of to its whole version history, which grows for the entire
        // life of the campaign. The liquidity filter is applied after the
        // version is picked, otherwise a closed position would resurface
        // through its last non-zero version.
        let rows = client
            .query(
                "SELECT p.id AS position_id, v.owner, v.liquidity, p.lower_tick, p.upper_tick, p.tokenized_vault_id
                FROM positions p
                    CROSS JOIN LATERAL (
                        SELECT pv.owner, pv.liquidity
                        FROM position_versions pv
                        WHERE pv.chain_id = p.chain_id
                            AND pv.pool_address = p.pool_address
                            AND pv.position_id = p.id
                            AND pv.block_number <= $3
                        ORDER BY pv.block_number DESC
                        LIMIT 1
                    ) v
                WHERE p.chain_id = $1 AND p.pool_address = $2 AND v.liquidity > 0",
                &[&self.chain_id, &pool_id, &block_number_param],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch positions for pool {pool_id} on chain {} at block {block_number}",
                    self.chain_id
                )
            })?;

        let mut positions = ConcentratedAmmPoolLiquidityPositions::default();
        for row in rows {
            let id: Vec<u8> = row.try_get("position_id")?;
            let tokenized_vault_id: Option<Vec<u8>> = row.try_get("tokenized_vault_id")?;
            positions.insert_base_position(ConcentratedAmmPoolLiquidityPosition {
                id: id.into(),
                owner: row.try_get("owner")?,
                liquidity: row.try_get("liquidity")?,
                lower_tick: row.try_get("lower_tick")?,
                upper_tick: row.try_get("upper_tick")?,
                tokenized_vault_id: tokenized_vault_id.map(Bytes::from),
            });
        }

        let rows = client
            .query(
                "SELECT sp.wrapper_address, sp.owner, v.liquidity
                FROM alm_strategy_positions sp
                    CROSS JOIN LATERAL (
                        SELECT spv.liquidity
                        FROM alm_strategy_position_versions spv
                        WHERE spv.chain_id = sp.chain_id
                            AND spv.wrapper_address = sp.wrapper_address
                            AND spv.owner = sp.owner
                            AND spv.block_number <= $3
                        ORDER BY spv.block_number DESC
                        LIMIT 1
                    ) v
                WHERE sp.chain_id = $1 AND sp.pool_address = $2 AND v.liquidity > 0",
                &[&self.chain_id, &pool_id, &block_number_param],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch ALM strategy positions for pool {pool_id} on chain {} at block {block_number}",
                    self.chain_id
                )
            })?;

        for row in rows {
            let vault_id: Vec<u8> = row.try_get("wrapper_address")?;
            let owner: Address = row.try_get("owner")?;
            let shares: U256 = row.try_get("liquidity")?;
            positions.insert_tokenized_vault_position(TokenizedVaultPosition {
                owner,
                shares,
                vault_id: vault_id.into(),
            })?;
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
        anyhow::bail!("Indexed Velodrome data source does not support real-time event processing")
    }
}
