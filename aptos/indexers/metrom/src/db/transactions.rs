use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Transaction;
use chrono::DateTime;
use tracing::Instrument;

use crate::db::native_u64_to_wrapped_u64;

use super::Db;

impl Db {
    pub async fn insert_transaction(&self, transaction: &Transaction) -> anyhow::Result<()> {
        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO transactions(
                    chain_id,
                    version,
                    block_number,
                    \"timestamp\"
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4
                ) ON CONFLICT DO NOTHING",
                &[
                    &self.chain_id,
                    &native_u64_to_wrapped_u64(transaction.version)?,
                    &native_u64_to_wrapped_u64(transaction.block_height)?,
                    &DateTime::from_timestamp(
                        transaction
                            .timestamp
                            .context("Transaction has no timestamp")?
                            .seconds,
                        0,
                    )
                    .context("Could not build chrono timestamp from transaction timestamp")?
                    .naive_utc(),
                ],
            )
            .in_current_span()
            .await?;

        Ok(())
    }
}
