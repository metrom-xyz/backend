use carbon_core::transaction::TransactionMetadata;
use chrono::DateTime;

use metrom_solana_indexer_sdk::utils::native_u64_to_wrapped_u64;

use super::BatchDb;

impl BatchDb {
    pub async fn insert_transaction(
        &self,
        chain_id: i32,
        transaction: &TransactionMetadata,
    ) -> anyhow::Result<()> {
        self.0
            .execute(
                "INSERT INTO transactions(
                    chain_id,
                    \"hash\",
                    slot,
                    \"timestamp\",
                    fee_payer
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5
                ) ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &transaction.signature.as_ref(),
                    &native_u64_to_wrapped_u64(transaction.slot)?,
                    &DateTime::from_timestamp(transaction.block_time.unwrap(), 0)
                        .unwrap()
                        .naive_utc(),
                    &transaction.fee_payer.as_ref(),
                ],
            )
            .await?;

        Ok(())
    }
}
