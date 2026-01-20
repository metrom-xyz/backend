use std::collections::HashSet;

use alloy::primitives::U64;
use anyhow::Context;
use metrom_aptos_indexer_sdk::traits::AptosIndexerDb;
use metrom_commons::{db, types::address::Address};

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

    pub async fn get_all_position_ids(&self, chain_id: i32) -> anyhow::Result<HashSet<Address>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "SELECT DISTINCT(id) FROM positions WHERE chain_id = $1",
                &[&chain_id],
            )
            .await?;

        let mut ids: HashSet<Address> = HashSet::new();
        for row in rows {
            ids.insert(row.try_get("id")?);
        }

        Ok(ids)
    }
}

#[async_trait::async_trait]
impl AptosIndexerDb for Db {
    type BatchDb = BatchDb;

    async fn get_latest_indexed_version(&self, chain_id: i32) -> anyhow::Result<Option<u64>> {
        let maybe_row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT last_success_version FROM checkpoints WHERE chain_id = $1",
                &[&chain_id],
            )
            .await?;
        if let Some(row) = maybe_row {
            let version: U64 = row.try_get("last_success_version")?;
            let version: u64 = version.try_into().unwrap(); //safe to unwrap
            Ok(Some(version))
        } else {
            Ok(None)
        }
    }

    async fn begin_indexing_batch(&self) -> anyhow::Result<BatchDb> {
        let db_client = self.pool.get().await?;
        db_client.execute("BEGIN", &[]).await?;

        Ok(BatchDb::new(db_client))
    }
}
