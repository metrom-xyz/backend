use std::collections::HashSet;

use alloy::primitives::U64;
use anyhow::Context;
use metrom_commons::{db, types::address::Address};
use metrom_hypersync_indexer_sdk::traits::HyperSyncIndexerDb;

use crate::batch_db::BatchDb;

#[derive(Clone)]
pub struct Db {
    pool: deadpool_postgres::Pool,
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
}

#[async_trait::async_trait]
impl HyperSyncIndexerDb for Db {
    type BatchDb = BatchDb;

    async fn get_latest_indexed_block(&self, chain_id: i32) -> anyhow::Result<Option<u64>> {
        let maybe_row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT last_success_block_number FROM checkpoints WHERE chain_id = $1",
                &[&chain_id],
            )
            .await?;
        if let Some(row) = maybe_row {
            let block: U64 = row.try_get("last_success_block_number")?;
            let block: u64 = block.try_into().unwrap(); //safe to unwrap
            Ok(Some(block))
        } else {
            Ok(None)
        }
    }

    async fn begin_indexing_batch(&self, chain_id: i32) -> anyhow::Result<BatchDb> {
        BatchDb::new(chain_id, self.pool.get().await?).await
    }
}
