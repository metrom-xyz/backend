use alloy::primitives::{B256, U64};
use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Transaction;
use metrom_commons::types::address::Address;
use tracing::Instrument;

use crate::db::{get_event_id, native_u64_to_wrapped_u64};

use super::Db;

impl Db {
    #[allow(clippy::too_many_arguments)]
    pub async fn insert_claim_event(
        &self,
        transacton: &Transaction,
        index: usize,
        metrom_address: Address,
        campaign_id: B256,
        token_address: Address,
        amount: U64,
        receiver: Address,
    ) -> anyhow::Result<()> {
        self.insert_transaction(transacton)
            .await
            .context("Could not insert transaction entity in the database")?;

        self.ensure_tokens_exist(vec![token_address])
            .await
            .context("Could not ensure reward tokens existed in the database")?;

        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO claim_events(
                    chain_id,
                    id,
                    transaction_version,
                    metrom_address,
                    campaign_id,
                    token_address,
                    amount,
                    receiver
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6,
                    $7,
                    $8
                )",
                &[
                    &self.chain_id,
                    &get_event_id(transacton, index),
                    &native_u64_to_wrapped_u64(transacton.version)?,
                    &metrom_address,
                    &campaign_id,
                    &token_address,
                    &amount,
                    &receiver,
                ],
            )
            .in_current_span()
            .await?;
        Ok(())
    }
}
