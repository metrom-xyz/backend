use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::{
    Transaction, transaction::TxnData,
};
use chrono::DateTime;
use metrom_commons::types::address::Address;
use tracing::Instrument;

use crate::db::native_u64_to_wrapped_u64;

use super::Db;

impl Db {
    pub async fn insert_transaction(
        &self,
        chain_id: i32,
        transaction: &Transaction,
    ) -> anyhow::Result<()> {
        let txn_data = transaction
            .txn_data
            .as_ref()
            .context("No data for transaction")?;
        let sender: Address = match txn_data {
            TxnData::User(data) => data
                .request
                .as_ref()
                .context("No request in transaction data")?
                .sender
                .parse()
                .context("Could not parse transaction sender")?,
            _ => anyhow::bail!("Unsupported transaction type"),
        };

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
                    &sender,
                ],
            )
            .in_current_span()
            .await?;

        Ok(())
    }
}
