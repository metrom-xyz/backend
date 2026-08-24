use std::collections::HashSet;

use alloy::primitives::B256;
use anyhow::Context;
use chrono::{Duration, NaiveDateTime};
use metrom_commons::{db, types::address::Address};

use crate::batch_db::BatchDb;

#[derive(Clone)]
pub struct Db {
    pool: deadpool_postgres::Pool,
}

#[derive(Debug, Clone)]
pub struct PoolState {
    pub pool_address: Address,
    pub last_indexed_block: i64,
}

pub struct ChainStats {
    pub active_pools: u64,
    pub paused_pools: u64,
    pub min_indexed_block: i64,
    pub max_indexed_block: i64,
}

impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
        pool_size: usize,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            pool: db::connect(connection_string, ca_certificate_path, pool_size)
                .await
                .context("Could not connect to the database")?,
        })
    }

    pub async fn active_pools(&self, chain_id: i32) -> anyhow::Result<Vec<PoolState>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "SELECT pool_address, last_indexed_block
                FROM indexing_checkpoints
                WHERE chain_id = $1 AND active = TRUE",
                &[&chain_id],
            )
            .await
            .with_context(|| format!("Could not load active pools for chain {chain_id}"))?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(PoolState {
                pool_address: row.try_get("pool_address")?,
                last_indexed_block: row.try_get("last_indexed_block")?,
            });
        }
        Ok(out)
    }

    pub async fn pool_has_relevant_campaign(
        &self,
        chain_id: i32,
        pool_address: Address,
        cooldown: Duration,
    ) -> anyhow::Result<bool> {
        let cutoff = chrono::Utc::now().naive_utc() - cooldown;
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT EXISTS (
                    SELECT 1 FROM indexing_tasks
                    WHERE chain_id = $1 AND pool_address = $2 AND to_time > $3
                ) AS has_active",
                &[&chain_id, &pool_address, &cutoff],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not check relevant campaigns for pool {pool_address} on chain {chain_id}"
                )
            })?;
        Ok(row.try_get("has_active")?)
    }

    pub async fn upsert_checkpoint(
        &self,
        chain_id: i32,
        pool_address: Address,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO indexing_checkpoints (chain_id, pool_address)
                VALUES ($1, $2)
                ON CONFLICT (chain_id, pool_address) DO UPDATE SET active = TRUE",
                &[&chain_id, &pool_address],
            )
            .await
            .with_context(|| {
                format!("Could not upsert checkpoint for pool {pool_address} on chain {chain_id}")
            })?;
        Ok(())
    }

    pub async fn upsert_indexing_task(
        &self,
        chain_id: i32,
        pool_address: Address,
        campaign_id: B256,
        from_time: NaiveDateTime,
        to_time: NaiveDateTime,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO indexing_tasks (chain_id, pool_address, campaign_id, from_time, to_time)
                VALUES ($1, $2, $3, $4, $5)
                ON CONFLICT (chain_id, pool_address, campaign_id) DO UPDATE
                SET from_time = EXCLUDED.from_time,
                    to_time   = EXCLUDED.to_time",
                &[
                    &chain_id,
                    &pool_address,
                    &campaign_id.as_slice(),
                    &from_time,
                    &to_time,
                ],
            )
            .await
            .with_context(|| {
                format!("Could not upsert indexing task for pool {pool_address} on chain {chain_id}")
            })?;
        Ok(())
    }

    pub async fn mark_paused(&self, chain_id: i32, pool_address: Address) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
            .execute(
                "UPDATE indexing_checkpoints SET active = FALSE
                WHERE chain_id = $1 AND pool_address = $2",
                &[&chain_id, &pool_address],
            )
            .await
            .with_context(|| {
                format!("Could not pause pool {pool_address} on chain {chain_id}")
            })?;
        Ok(())
    }

    pub async fn get_all_pool_addresses(&self, chain_id: i32) -> anyhow::Result<HashSet<Address>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "SELECT DISTINCT(\"address\") AS \"address\" FROM pools WHERE chain_id = $1",
                &[&chain_id],
            )
            .await?;

        let mut addresses: HashSet<Address> = HashSet::new();
        for row in rows {
            addresses.insert(row.try_get("address")?);
        }

        Ok(addresses)
    }

    pub async fn get_all_alm_wrapper_addresses(
        &self,
        chain_id: i32,
    ) -> anyhow::Result<HashSet<Address>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "SELECT wrapper_address FROM alm_strategies WHERE chain_id = $1",
                &[&chain_id],
            )
            .await?;

        let mut addresses: HashSet<Address> = HashSet::new();
        for row in rows {
            addresses.insert(row.try_get("wrapper_address")?);
        }

        Ok(addresses)
    }

    pub async fn get_alm_wrapper_addresses_for_pool(
        &self,
        chain_id: i32,
        pool_address: Address,
    ) -> anyhow::Result<Vec<Address>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "SELECT wrapper_address FROM alm_strategies
                WHERE chain_id = $1 AND pool_address = $2",
                &[&chain_id, &pool_address],
            )
            .await
            .with_context(|| {
                format!("Could not load ALM wrappers for pool {pool_address} on chain {chain_id}")
            })?;

        let mut addresses = Vec::with_capacity(rows.len());
        for row in rows {
            addresses.push(row.try_get("wrapper_address")?);
        }

        Ok(addresses)
    }

    pub async fn begin_batch(&self, chain_id: i32) -> anyhow::Result<BatchDb> {
        BatchDb::new(chain_id, self.pool.get().await?).await
    }

    pub async fn delete_stale_tasks(
        &self,
        chain_id: i32,
        retention_cutoff: NaiveDateTime,
    ) -> anyhow::Result<u64> {
        let deleted = self
            .pool
            .get()
            .await?
            .execute(
                "DELETE FROM indexing_tasks
                WHERE chain_id = $1 AND to_time <= $2",
                &[&chain_id, &retention_cutoff],
            )
            .await
            .with_context(|| format!("Could not delete stale tasks for chain {chain_id}"))?;
        Ok(deleted)
    }

    pub async fn chain_stats(&self, chain_id: i32) -> anyhow::Result<ChainStats> {
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT
                    COUNT(*) FILTER (WHERE active)     AS active_pools,
                    COUNT(*) FILTER (WHERE NOT active) AS paused_pools,
                    COALESCE(MIN(last_indexed_block) FILTER (WHERE active), 0) AS min_indexed,
                    COALESCE(MAX(last_indexed_block) FILTER (WHERE active), 0) AS max_indexed
                FROM indexing_checkpoints
                WHERE chain_id = $1",
                &[&chain_id],
            )
            .await
            .with_context(|| format!("Could not fetch stats for chain {chain_id}"))?;
        Ok(ChainStats {
            active_pools: row.try_get::<_, i64>("active_pools")? as u64,
            paused_pools: row.try_get::<_, i64>("paused_pools")? as u64,
            min_indexed_block: row.try_get::<_, i64>("min_indexed")?,
            max_indexed_block: row.try_get::<_, i64>("max_indexed")?,
        })
    }
}
