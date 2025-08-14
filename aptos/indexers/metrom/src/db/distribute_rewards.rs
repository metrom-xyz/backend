use alloy::primitives::B256;
use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Transaction;
use metrom_commons::types::address::Address;
use tracing::Instrument;

use crate::db::{get_event_id, native_u64_to_wrapped_u64};

use super::Db;

impl Db {
    pub async fn insert_distribute_reward_event(
        &self,
        chain_id: i32,
        transacton: &Transaction,
        index: usize,
        metrom_address: Address,
        campaign_id: B256,
        root: B256,
    ) -> anyhow::Result<()> {
        self.insert_transaction(chain_id, transacton)
            .in_current_span()
            .await
            .context("Could not insert transaction entity in the database")?;

        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO distribute_reward_events(
                    chain_id,
                    id,
                    transaction_version,
                    metrom_address,
                    campaign_id,
                    \"root\"
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6
                )",
                &[
                    &chain_id,
                    &get_event_id(transacton, index),
                    &native_u64_to_wrapped_u64(transacton.version)?,
                    &metrom_address,
                    &campaign_id,
                    &root,
                ],
            )
            .in_current_span()
            .await?;
        Ok(())
    }
}
