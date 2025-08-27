use metrom_aptos_indexer_sdk::{types::ProcessableTransaction, utils::native_u64_to_wrapped_u64};
use tracing::Instrument;

use super::Db;

impl Db {
    pub async fn insert_transaction(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO transactions(
                    chain_id,
                    version,
                    block_number,
                    \"timestamp\",
                    \"from\"
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5
                ) ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &native_u64_to_wrapped_u64(transaction.version)?,
                    &native_u64_to_wrapped_u64(transaction.block_number)?,
                    &transaction.timestamp,
                    &transaction.sender,
                ],
            )
            .in_current_span()
            .await?;

        Ok(())
    }
}
