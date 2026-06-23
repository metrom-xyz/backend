use std::collections::HashMap;

use alloy::primitives::{Bytes, U64, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use futures::{StreamExt, stream::FuturesUnordered};
use metrom_commons::types::{
    address::Address,
    amm_pool_id::AmmPoolId,
    positions::{
        ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions,
        TokenizedVaultPosition,
    },
};
use tokio_postgres::types::Type;

use crate::{
    aptos_indexer::hyperion::HyperionAptosIndexerClient,
    traits::{
        DataSource, Update, amm::concentrated_liquidity::{
            ConcentratedAmmPoolUpdateEvent, ConcentratedLiquidityAmmPool,
            ConcentratedLiquidityProcessableAmmDataSource, TokenAddressWithDecimals,
        }
    },
};

#[async_trait::async_trait]
impl ConcentratedLiquidityProcessableAmmDataSource for HyperionAptosIndexerClient {
    fn supports_jit_indexing(&self) -> bool {
        false
    }

    async fn register_jit_indexing_task(
        &self,
        _pool_id: AmmPoolId,
        _campaign_id: alloy::primitives::B256,
        _from_time: NaiveDateTime,
        _to_time: NaiveDateTime,
    ) -> anyhow::Result<()> {
        anyhow::bail!("This data source does not support JIT indexing")
    }
    
    async fn fetch_concentrated_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityAmmPool> {
        let block_number: U64 = block_number
            .try_into()
            .with_context(|| format!("Could not convert block number {block_number} to U64"))?;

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
                    pv.sqrt_price_x64
                FROM pool_versions pv
                    JOIN pools p ON p.chain_id = pv.chain_id
                        AND p.id = pv.pool_id
                    JOIN tokens t0 ON t0.chain_id = p.chain_id
                        AND t0.address = p.token_a
                    JOIN tokens t1 ON t1.chain_id = p.chain_id
                        AND t1.address = p.token_b
                WHERE pv.chain_id = $1
                    AND pv.pool_id = $2
                    AND pv.block_number <= $3
                ORDER BY pv.block_number DESC
                LIMIT 1",
                &[&self.chain_id, &pool_id, &block_number],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch concentrated pool state in chain with id {} at block {}",
                    self.chain_id, block_number
                )
            })?;

        let sqrt_price_x64: U256 = row.try_get("sqrt_price_x64")?;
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
        let mut tokenized_vault_positions: HashMap<Bytes, Vec<TokenizedVaultPosition>> =
            HashMap::new();

        let mut futures = self
            .tokenized_vaults
            .iter()
            .map(|tokenized_vault| tokenized_vault.fetch_positions_at_block(block_number, pool_id))
            .collect::<FuturesUnordered<_>>();

        while let Some(result) = futures.next().await {
            tokenized_vault_positions
                .extend(result.context("Could not fetch tokenized vault positions")?);
        }

        let block_number: U64 = block_number
            .try_into()
            .with_context(|| format!("Could not convert block number {block_number} to U64"))?;

        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "SELECT DISTINCT ON (pv.position_id)
                    pv.position_id,
                    p.lower_tick,
                    p.upper_tick,
                    pv.owner,
                    pv.liquidity
                FROM position_versions pv JOIN positions p
                    ON p.chain_id = pv.chain_id
                        AND p.id = pv.position_id
                WHERE pv.chain_id = $1
                    AND pv.pool_id = $2
                    AND pv.block_number <= $3
                    AND pv.deleted = FALSE
                    AND pv.liquidity > 0
                ORDER BY pv.position_id, pv.block_number DESC",
                &[
                    (&self.chain_id, Type::INT4),
                    (&pool_id, Type::BYTEA),
                    (&block_number, Type::NUMERIC),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch positions in chain with id {} at block {}",
                    self.chain_id, block_number
                )
            })?;

        let mut positions = ConcentratedAmmPoolLiquidityPositions::default();

        for row in rows {
            let id: Vec<u8> = row.try_get("position_id")?;
            let owner: Address = row.try_get("owner")?;

            let tokenized_vault_id: Bytes = owner.into();
            let tokenized_vault_id = if tokenized_vault_positions.contains_key(&tokenized_vault_id)
            {
                Some(tokenized_vault_id)
            } else {
                None
            };

            positions.insert_base_position(ConcentratedAmmPoolLiquidityPosition {
                id: id.into(),
                owner,
                liquidity: row.try_get("liquidity")?,
                lower_tick: row.try_get("lower_tick")?,
                upper_tick: row.try_get("upper_tick")?,
                tokenized_vault_id,
            });
        }

        for tokenized_vault_positions in tokenized_vault_positions.into_values() {
            for tokenized_vault_position in tokenized_vault_positions {
                positions.insert_tokenized_vault_position(tokenized_vault_position)?;
            }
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
        anyhow::bail!("Hyperion data source does not support real-time events procesing");
    }

    async fn pool_ready(
        &self,
        _pool_id: AmmPoolId,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<bool> {
        self.ready(timestamp).await
    }
}
