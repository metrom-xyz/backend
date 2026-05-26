use std::collections::HashMap;

use alloy::primitives::U256;
use anyhow::Context;
use chrono::NaiveDateTime;
use deadpool_postgres::Pool;
use metrom_commons::{db::DbConnectError, types::address::Address};
use tokio_postgres::types::Type;

use crate::traits::{
    DataSource,
    fungible_assets::{FungibleAssetTransferEvent, FungibleAssetsDataSource},
};

pub struct HypersyncIndexedFungibleAssetsClient {
    chain_id: i32,
    pool: Pool,
}

impl HypersyncIndexedFungibleAssetsClient {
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

    async fn last_indexed_block(&self, asset: Address) -> anyhow::Result<Option<i64>> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT last_indexed_block, status
                FROM indexing_checkpoints
                WHERE chain_id = $1 AND token = $2",
                &[&self.chain_id, &asset],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not read indexing checkpoint for token {asset} on chain {}",
                    self.chain_id
                )
            })?;

        let Some(row) = row else {
            return Ok(None);
        };

        let status: String = row.try_get("status")?;
        if status == "stuck" {
            anyhow::bail!(
                "Indexer marked token {asset} on chain {} as stuck; cannot serve holders",
                self.chain_id
            );
        }

        Ok(Some(row.try_get("last_indexed_block")?))
    }
}

#[async_trait::async_trait]
impl DataSource for HypersyncIndexedFungibleAssetsClient {
    /// The indexer caught-up state is per-token, not per-chain. Per-token
    /// readiness is validated inside `fetch_positions` where the requested
    /// asset is known. We always answer `true` here so the global
    /// `enforce_data_source_ready` short-circuit doesn't fire — the
    /// per-token check below produces a clearer error message when the
    /// token is mid-backfill.
    async fn ready(&self, _: NaiveDateTime) -> anyhow::Result<bool> {
        Ok(true)
    }
}

#[async_trait::async_trait]
impl FungibleAssetsDataSource for HypersyncIndexedFungibleAssetsClient {
    async fn fetch_positions(
        &self,
        asset: Address,
        block_number: i64,
    ) -> anyhow::Result<HashMap<Address, U256>> {
        let last_indexed_block = self.last_indexed_block(asset).await?.ok_or_else(|| {
            anyhow::anyhow!(
                "Token {asset} is not registered with the indexer on chain {}",
                self.chain_id
            )
        })?;

        if last_indexed_block < block_number {
            anyhow::bail!(
                "Indexer for token {asset} on chain {} is at block {last_indexed_block}, \
                 requested {block_number}; backfill still catching up",
                self.chain_id,
            );
        }

        if last_indexed_block == block_number {
            return self.read_current_balances(asset).await;
        }

        self.replay_balances_at(asset, block_number).await
    }

    async fn is_asset_supported(&self, _asset: Address) -> anyhow::Result<bool> {
        Ok(true)
    }

    fn supports_fungible_asset_updates(&self) -> bool {
        true
    }

    async fn fetch_transfers(
        &self,
        asset: Address,
        from_block: i64,
        to_block: i64,
    ) -> anyhow::Result<Vec<FungibleAssetTransferEvent>> {
        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "SELECT block_number, block_time, log_index,
                        from_address, to_address, value
                FROM transfers
                WHERE chain_id = $1 AND token = $2
                  AND block_number BETWEEN $3 AND $4
                ORDER BY block_number ASC, log_index ASC",
                &[
                    (&self.chain_id, Type::INT4),
                    (&asset, Type::BYTEA),
                    (&from_block, Type::INT8),
                    (&to_block, Type::INT8),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch transfers for token {asset} in [{from_block}, {to_block}] on chain {}",
                    self.chain_id
                )
            })?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(FungibleAssetTransferEvent {
                block_number: row.try_get("block_number")?,
                block_time: row.try_get("block_time")?,
                log_index: row.try_get("log_index")?,
                from: row.try_get("from_address")?,
                to: row.try_get("to_address")?,
                value: row.try_get("value")?,
            });
        }
        Ok(out)
    }
}

impl HypersyncIndexedFungibleAssetsClient {
    async fn read_current_balances(
        &self,
        asset: Address,
    ) -> anyhow::Result<HashMap<Address, U256>> {
        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "SELECT account, balance
                FROM balances
                WHERE chain_id = $1 AND token = $2 AND balance > 0",
                &[(&self.chain_id, Type::INT4), (&asset, Type::BYTEA)],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not read current balances for token {asset} on chain {}",
                    self.chain_id
                )
            })?;

        let mut out = HashMap::with_capacity(rows.len());
        for row in rows {
            let account: Address = row.try_get("account")?;
            let balance: U256 = row.try_get("balance")?;
            out.insert(account, balance);
        }
        Ok(out)
    }

    async fn replay_balances_at(
        &self,
        asset: Address,
        block_number: i64,
    ) -> anyhow::Result<HashMap<Address, U256>> {
        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "SELECT account, SUM(delta) AS balance
                FROM (
                    SELECT to_address   AS account,  value AS delta
                    FROM transfers
                    WHERE chain_id = $1 AND token = $2 AND block_number <= $3
                    UNION ALL
                    SELECT from_address AS account, -value AS delta
                    FROM transfers
                    WHERE chain_id = $1 AND token = $2 AND block_number <= $3
                ) t
                GROUP BY account
                HAVING SUM(delta) > 0",
                &[
                    (&self.chain_id, Type::INT4),
                    (&asset, Type::BYTEA),
                    (&block_number, Type::INT8),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not replay balances for token {asset} at block {block_number} on chain {}",
                    self.chain_id
                )
            })?;

        let mut out = HashMap::with_capacity(rows.len());
        for row in rows {
            let account: Address = row.try_get("account")?;
            let balance: U256 = row.try_get("balance")?;
            out.insert(account, balance);
        }
        Ok(out)
    }
}
