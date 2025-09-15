use alloy::primitives::{I256, U64};
use anyhow::Context;
use chrono::{NaiveDateTime, Utc};
use metrom_aptos_indexer_sdk::{
    types::{AptosIndexerDb, ProcessableTransaction},
    utils::{get_event_id, native_u64_to_wrapped_u64},
};
use metrom_commons::{db, types::address::Address};
use tracing::Instrument;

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
                .in_current_span()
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
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO supported_assets(chain_id, asset)
                SELECT $1, assets FROM UNNEST($2::BYTEA[]) AS t(assets)
                ON CONFLICT DO NOTHING",
                &[&chain_id, &assets],
            )
            .in_current_span()
            .await?;

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_event(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        event_index: usize,
        oft: Address,
        asset: Address,
        account: Address,
        delta: I256,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO events(
                    chain_id,
                    id,
                    \"timestamp\",
                    oft,
                    asset,
                    account,
                    delta
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6,
                    $7
                ) ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &get_event_id(transaction, event_index),
                    &transaction.timestamp,
                    &oft,
                    &asset,
                    &account,
                    &delta,
                ],
            )
            .in_current_span()
            .await?;

        Ok(())
    }
}

#[async_trait::async_trait]
impl AptosIndexerDb for Db {
    async fn get_latest_indexed_version(&self, chain_id: i32) -> anyhow::Result<Option<u64>> {
        let maybe_row = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_opt(
                "SELECT last_success_version FROM checkpoints WHERE chain_id = $1",
                &[&chain_id],
            )
            .in_current_span()
            .await?;
        if let Some(row) = maybe_row {
            let version: U64 = row.try_get("last_success_version")?;
            let version: u64 = version.try_into().unwrap(); //safe to unwrap
            Ok(Some(version))
        } else {
            Ok(None)
        }
    }

    async fn update_checkpoint(
        &self,
        chain_id: i32,
        last_success_version: u64,
        last_transaction_timestamp: Option<NaiveDateTime>,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO checkpoints(
                    chain_id,
                    last_success_version,
                    last_updated,
                    last_transaction_timestamp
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
                    last_transaction_timestamp = EXCLUDED.last_transaction_timestamp",
                &[
                    &chain_id,
                    &native_u64_to_wrapped_u64(last_success_version)?,
                    &Utc::now().naive_utc(),
                    &last_transaction_timestamp,
                ],
            )
            .in_current_span()
            .await?;
        Ok(())
    }
}
