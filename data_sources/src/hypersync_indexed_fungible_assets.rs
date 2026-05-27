use std::{collections::HashMap, time::Duration};

use alloy::primitives::{B256, Bytes, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use deadpool_postgres::Pool;
use metrom_commons::{
    clients::{RetryableReqwestClient, get_retryable_http_client},
    types::address::Address,
};
use serde::Serialize;
use tokio_postgres::types::Type;

use crate::traits::{
    DataSource, Update,
    fungible_assets::{FungibleAssetUpdateEvent, FungibleAssetsDataSource},
};

const REGISTER_TIMEOUT: Duration = Duration::from_secs(10);

pub struct HypersyncIndexedFungibleAssetsClient {
    chain_id: i32,
    pool: Pool,
    indexer_endpoint: Option<String>,
    http: RetryableReqwestClient,
}

#[derive(Serialize)]
struct RegisterPayload {
    chain_id: i32,
    token: Address,
    campaign_id: B256,
    from_time: NaiveDateTime,
    to_time: NaiveDateTime,
}

impl HypersyncIndexedFungibleAssetsClient {
    pub async fn new(
        chain_id: i32,
        connection_string: String,
        ca_certificate_path: Option<String>,
        indexer_endpoint: Option<String>,
    ) -> anyhow::Result<Self> {
        let pool = metrom_commons::db::connect(connection_string, ca_certificate_path, 1).await?;
        let http = get_retryable_http_client(REGISTER_TIMEOUT)?;
        Ok(Self {
            chain_id,
            pool,
            indexer_endpoint: indexer_endpoint.map(|s| s.trim_end_matches('/').into()),
            http,
        })
    }

    async fn last_indexed_block(&self, asset: Address) -> anyhow::Result<Option<i64>> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT last_indexed_block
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
        match row {
            Some(row) => Ok(Some(row.try_get("last_indexed_block")?)),
            None => Ok(None),
        }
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
    ) -> anyhow::Result<Vec<Update<FungibleAssetUpdateEvent>>> {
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
            let block_number: i64 = row.try_get("block_number")?;
            let block_time: NaiveDateTime = row.try_get("block_time")?;
            let log_index: i32 = row.try_get("log_index")?;
            let from: Address = row.try_get("from_address")?;
            let to: Address = row.try_get("to_address")?;
            let value: U256 = row.try_get("value")?;

            let mut id = Vec::with_capacity(12);
            id.extend_from_slice(&block_number.to_be_bytes());
            id.extend_from_slice(&log_index.to_be_bytes());

            out.push(Update {
                id: Bytes::from(id),
                timestamp: block_time,
                event: FungibleAssetUpdateEvent::Transfer { from, to, value },
            });
        }
        Ok(out)
    }

    async fn register_indexing_task(
        &self,
        asset: Address,
        campaign_id: B256,
        from_time: NaiveDateTime,
        to_time: NaiveDateTime,
    ) -> anyhow::Result<()> {
        let Some(endpoint) = self.indexer_endpoint.as_deref() else {
            tracing::warn!(
                chain_id = self.chain_id,
                %asset,
                %campaign_id,
                "indexer_endpoint not configured; skipping push registration. \
                 The indexer will not learn about this task until manual registration."
            );
            return Ok(());
        };

        let url = format!("{endpoint}/v1/register");
        let payload = RegisterPayload {
            chain_id: self.chain_id,
            token: asset,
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
            anyhow::bail!("Indexer register call failed: status={status}, body={body}");
        }
        Ok(())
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
        match self.read_snapshot_block(asset).await? {
            Some(snapshot_block) if snapshot_block > block_number => anyhow::bail!(
                "Cannot replay balances for token {asset} at block {block_number} on chain {}: \
                 snapshot starts at block {snapshot_block}; older history has been compacted",
                self.chain_id,
            ),
            Some(snapshot_block) => {
                self.forward_replay_from_snapshot(asset, snapshot_block, block_number)
                    .await
            }
            None => self.reverse_replay_from_current(asset, block_number).await,
        }
    }

    async fn read_snapshot_block(&self, asset: Address) -> anyhow::Result<Option<i64>> {
        let row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT snapshot_block FROM balance_snapshots
                WHERE chain_id = $1 AND token = $2 LIMIT 1",
                &[&self.chain_id, &asset],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not read snapshot block for token {asset} on chain {}",
                    self.chain_id
                )
            })?;
        match row {
            Some(row) => Ok(Some(row.try_get("snapshot_block")?)),
            None => Ok(None),
        }
    }

    async fn forward_replay_from_snapshot(
        &self,
        asset: Address,
        snapshot_block: i64,
        target_block: i64,
    ) -> anyhow::Result<HashMap<Address, U256>> {
        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "WITH base AS (
                    SELECT account, balance::NUMERIC AS amount
                    FROM balance_snapshots
                    WHERE chain_id = $1 AND token = $2
                ),
                deltas AS (
                    SELECT to_address   AS account,  value::NUMERIC AS amount
                    FROM transfers
                    WHERE chain_id = $1 AND token = $2
                      AND block_number > $3 AND block_number <= $4
                    UNION ALL
                    SELECT from_address AS account, -(value::NUMERIC) AS amount
                    FROM transfers
                    WHERE chain_id = $1 AND token = $2
                      AND block_number > $3 AND block_number <= $4
                ),
                merged AS (
                    SELECT account, amount FROM base
                    UNION ALL
                    SELECT account, amount FROM deltas
                )
                SELECT account, SUM(amount)::NUMERIC AS balance
                FROM merged
                GROUP BY account
                HAVING SUM(amount) > 0",
                &[
                    (&self.chain_id, Type::INT4),
                    (&asset, Type::BYTEA),
                    (&snapshot_block, Type::INT8),
                    (&target_block, Type::INT8),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not forward-replay balances for token {asset} at block {target_block} from snapshot at {snapshot_block} on chain {}",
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

    async fn reverse_replay_from_current(
        &self,
        asset: Address,
        block_number: i64,
    ) -> anyhow::Result<HashMap<Address, U256>> {
        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "WITH deltas_after AS (
                    SELECT to_address   AS account,  value AS delta
                    FROM transfers
                    WHERE chain_id = $1 AND token = $2 AND block_number > $3
                    UNION ALL
                    SELECT from_address AS account, -value AS delta
                    FROM transfers
                    WHERE chain_id = $1 AND token = $2 AND block_number > $3
                ),
                net AS (
                    SELECT account, SUM(delta) AS d FROM deltas_after GROUP BY account
                )
                SELECT b.account,
                       (b.balance - COALESCE(net.d, 0))::NUMERIC AS balance
                FROM balances b
                LEFT JOIN net ON net.account = b.account
                WHERE b.chain_id = $1 AND b.token = $2
                  AND (b.balance - COALESCE(net.d, 0)) > 0",
                &[
                    (&self.chain_id, Type::INT4),
                    (&asset, Type::BYTEA),
                    (&block_number, Type::INT8),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not reverse-replay balances for token {asset} at block {block_number} on chain {}",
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
