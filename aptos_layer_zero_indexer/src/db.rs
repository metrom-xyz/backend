use alloy::primitives::{I256, U64};
use anyhow::Context;
use chrono::{NaiveDateTime, Utc};
use metrom_aptos_indexer_sdk::{
    traits::{AptosIndexerDb, BatchAptosIndexerDb, ProcessableTransaction},
    utils::{get_event_id, native_u64_to_wrapped_u64},
};
use metrom_commons::{db, types::address::Address};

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

    pub async fn upsert_supported_assets(
        &self,
        chain_id: i32,
        assets: Vec<Address>,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO supported_assets(chain_id, asset)
                SELECT $1, assets FROM UNNEST($2::BYTEA[]) AS t(assets)
                ON CONFLICT DO NOTHING",
                &[&chain_id, &assets],
            )
            .await?;

        Ok(())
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

        Ok(BatchDb(db_client))
    }
}

pub struct BatchDb(deadpool_postgres::Client);

impl BatchDb {
    #[allow(clippy::too_many_arguments)]
    pub async fn insert_event(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        event_index: usize,
        asset: Address,
        account: Address,
        delta: I256,
    ) -> anyhow::Result<()> {
        self.0
            .execute(
                "INSERT INTO events(
                    chain_id,
                    id,
                    \"timestamp\",
                    asset,
                    account,
                    delta
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6
                ) ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &get_event_id(transaction, event_index),
                    &transaction.timestamp,
                    &asset,
                    &account,
                    &delta,
                ],
            )
            .await?;

        Ok(())
    }
}

#[async_trait::async_trait]
impl BatchAptosIndexerDb for BatchDb {
    async fn update_checkpointing(
        &mut self,
        chain_id: i32,
        tx_version: u64,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<()> {
        self.0
            .execute(
                "INSERT INTO checkpoints(
                    chain_id,
                    last_success_version,
                    last_updated,
                    last_success_timestamp
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4
                )
                ON CONFLICT (chain_id)
                DO UPDATE
                SET
                    last_success_version = EXCLUDED.last_success_version,
                    last_updated = EXCLUDED.last_updated,
                    last_success_timestamp = COALESCE(EXCLUDED.last_success_timestamp, checkpoints.last_success_timestamp)",
                &[
                    &chain_id,
                    &native_u64_to_wrapped_u64(tx_version)?,
                    &Utc::now().naive_utc(),
                    &timestamp,
                ],
            )
            .await?;
        Ok(())
    }

    async fn delete_stale_data(&mut self, _: i32, _: NaiveDateTime) -> anyhow::Result<u64> {
        // we do not delete stale data here
        Ok(0)
    }

    async fn commit(&mut self) -> anyhow::Result<()> {
        self.0.execute("COMMIT", &[]).await?;
        Ok(())
    }
}
