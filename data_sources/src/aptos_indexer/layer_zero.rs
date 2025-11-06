use anyhow::Context;
use chrono::NaiveDateTime;
use deadpool_postgres::Pool;
use metrom_commons::{db::DbConnectError, types::address::Address};
use tokio_postgres::types::Type;
use tracing::Instrument;

use crate::{
    aptos_indexer::utils::check_indexer_ready,
    traits::{
        DataSource, Update,
        bridge::{BridgeDataSource, BridgeUpdateEvent},
    },
    utils::sort_updates_by_id_asc,
};

pub struct LayerZeroAptosIndexerClient {
    chain_id: i32,
    pool: Pool,
}

impl LayerZeroAptosIndexerClient {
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
}

#[async_trait::async_trait]
impl DataSource for LayerZeroAptosIndexerClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_indexer_ready(self.chain_id, &self.pool, timestamp).await
    }
}

#[async_trait::async_trait]
impl BridgeDataSource for LayerZeroAptosIndexerClient {
    async fn fetch_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        asset: Address,
    ) -> anyhow::Result<Vec<Update<BridgeUpdateEvent>>> {
        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT
                    id,
                    \"timestamp\",
                    account,
                    delta
                FROM events
                WHERE chain_id = $1
                    AND asset = $2
                    AND \"timestamp\" > $3
                    AND \"timestamp\" <= $4",
                &[
                    (&self.chain_id, Type::INT4),
                    (&asset, Type::BYTEA),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch bridge updates in chain with id {} in range {} to {}",
                    self.chain_id, from, to
                )
            })?;

        let mut updates = vec![];
        for row in rows {
            let id: Vec<u8> = row.try_get("id")?;

            updates.push(Update {
                id: id.into(),
                timestamp: row.try_get("timestamp")?,
                event: BridgeUpdateEvent {
                    account: row.try_get("account")?,
                    delta: row.try_get("delta")?,
                },
            });
        }

        Ok(sort_updates_by_id_asc(updates))
    }

    async fn fetch_supported_assets(&self) -> anyhow::Result<Vec<Address>> {
        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT asset FROM supported_assets WHERE chain_id = $1",
                &[(&self.chain_id, Type::INT4)],
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch supported assets in chain with id {}",
                    self.chain_id
                )
            })?;

        let mut assets: Vec<Address> = vec![];
        for row in rows {
            assets.push(row.try_get("asset")?);
        }

        Ok(assets)
    }
}
