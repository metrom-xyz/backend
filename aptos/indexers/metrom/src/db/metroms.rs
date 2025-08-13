use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Transaction;
use metrom_commons::types::address::Address;
use tracing::Instrument;

use crate::db::native_u64_to_wrapped_u64;

use super::Db;

impl Db {
    pub async fn insert_metrom(
        &self,
        transaction: &Transaction,
        address: Address,
    ) -> anyhow::Result<()> {
        self.insert_transaction(transaction)
            .await
            .context("Could not insert transaction entity in the database")?;

        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO metroms(chain_id, \"address\", transaction_version) VALUES ($1, $2, $3)",
                &[
                    &self.chain_id,
                    &address,
                    &native_u64_to_wrapped_u64(transaction.version)?,
                ],
            )
            .in_current_span()
            .await?;
        Ok(())
    }
}
