use std::collections::HashMap;

use alloy::primitives::Bytes;
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::{
    db::DbConnectError,
    types::{amm_pool_id::AmmPoolId, positions::TokenizedVaultPosition},
};
use tokio_postgres::types::Type;

use crate::{
    aptos_indexer::utils::check_indexer_ready,
    traits::{
        DataSource, Update,
        tokenized_vault::{TokenizedVaultDataSource, TokenizedVaultUpdateEvent},
    },
};

pub struct GoblinAptosIndexerClient {
    chain_id: i32,
    pool: deadpool_postgres::Pool,
}

#[async_trait::async_trait]
impl DataSource for GoblinAptosIndexerClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_indexer_ready(self.chain_id, &self.pool, timestamp).await
    }
}

impl GoblinAptosIndexerClient {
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
impl TokenizedVaultDataSource for GoblinAptosIndexerClient {
    async fn fetch_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<HashMap<Bytes, Vec<TokenizedVaultPosition>>> {
        let mut positions: HashMap<Bytes, Vec<TokenizedVaultPosition>> = HashMap::new();

        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "SELECT DISTINCT ON (pv.position_id)
                    pv.position_id,
                    pv.vault_id,
                    pv.shares,
                    p.\"owner\"
                FROM position_versions pv
                    JOIN positions p
                        ON pv.chain_id = p.chain_id
                            AND pv.position_id = p.id
                    JOIN vaults v
                        ON pv.chain_id = v.chain_id
                            AND pv.vault_id = v.id
                WHERE pv.chain_id = $1
                    AND v.pool = $2
                    AND pv.block_number <= $3
                ORDER BY pv.position_id, pv.block_number DESC",
                &[
                    (&self.chain_id, Type::INT4),
                    (&pool_id, Type::BYTEA),
                    (&block_number, Type::INT8),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch positions in chain with id {} at block {}",
                    self.chain_id, block_number
                )
            })?;

        for row in rows {
            let vault_id: Vec<u8> = row.try_get("vault_id")?;
            let vault_id: Bytes = vault_id.into();

            positions
                .entry(vault_id.clone())
                .or_default()
                .push(TokenizedVaultPosition {
                    owner: row.try_get("owner")?,
                    shares: row.try_get("shares")?,
                    vault_id,
                });
        }

        Ok(positions)
    }

    fn supports_fetch_concentrated_updates_in_range(&self) -> bool {
        false
    }

    async fn fetch_updates_in_range(
        &self,
        _: AmmPoolId,
        _: NaiveDateTime,
        _: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<TokenizedVaultUpdateEvent>>> {
        anyhow::bail!("The Goblin data source does not support real-time events processing")
    }
}
