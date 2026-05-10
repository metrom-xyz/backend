use anyhow::Context;
use solana_signature::Signature;
use tokio_postgres::types::Type;

use crate::{
    db::Db,
    types::transactions::{Transaction, UpdatedTransaction},
};

impl Db {
    #[allow(unused)]
    pub async fn get_transactions(&self, chain_id: i32) -> anyhow::Result<Vec<Transaction>> {
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT
                    hash,
                    body,
                    last_valid_block_height,
                    broadcasted_at
                FROM transactions
                WHERE chain_type = 'svm' AND chain_id = $1
                ORDER BY broadcasted_at ASC",
                &[(&chain_id, Type::INT4)],
            )
            .await?;

        let mut transactions = vec![];
        for row in rows.into_iter() {
            let raw_signature: Vec<u8> = row.try_get("hash")?;
            let signature = Signature::try_from(raw_signature.as_slice())
                .context("Invalid signature length stored in transactions row")?;
            let last_valid_block_height: i64 = row.try_get("last_valid_block_height")?;
            transactions.push(Transaction {
                signature,
                body: row.try_get("body")?,
                last_valid_block_height: last_valid_block_height as u64,
                broadcasted_at: row.try_get("broadcasted_at")?,
            });
        }

        Ok(transactions)
    }

    #[allow(unused)]
    pub async fn insert_transaction(
        &self,
        chain_id: i32,
        tx: Transaction,
    ) -> anyhow::Result<()> {
        self.0
            .get()
            .await?
            .execute(
                "INSERT INTO transactions(
                    chain_type,
                    chain_id,
                    hash,
                    body,
                    last_valid_block_height,
                    broadcasted_at
                ) VALUES ('svm', $1, $2, $3, $4, $5)",
                &[
                    &chain_id,
                    &tx.signature.as_ref(),
                    &tx.body,
                    &(tx.last_valid_block_height as i64),
                    &tx.broadcasted_at,
                ],
            )
            .await?;

        Ok(())
    }

    #[allow(unused)]
    pub async fn update_transactions(
        &self,
        chain_id: i32,
        deletable_signatures: Vec<Signature>,
        updated_transaction: Option<UpdatedTransaction>,
    ) -> anyhow::Result<()> {
        let mut client = self.0.get().await?;
        let transaction = client.transaction().await?;

        let deletable_bytes: Vec<Vec<u8>> = deletable_signatures
            .iter()
            .map(|s| s.as_ref().to_vec())
            .collect();

        transaction
            .execute(
                "DELETE FROM transactions WHERE chain_type = 'svm' AND chain_id = $1 AND hash IN (SELECT UNNEST($2::BYTEA[]))",
                &[&chain_id, &deletable_bytes],
            )
            .await
            .context("Could not delete confirmed transactions")?;

        if let Some(updated) = updated_transaction {
            transaction
                .execute(
                    "UPDATE transactions
                    SET hash = $1,
                        body = $2,
                        last_valid_block_height = $3,
                        broadcasted_at = $4
                    WHERE chain_type = 'svm' AND chain_id = $5 AND hash = $6",
                    &[
                        &updated.new_signature.as_ref(),
                        &updated.new_body,
                        &(updated.new_last_valid_block_height as i64),
                        &updated.new_broadcasted_at,
                        &chain_id,
                        &updated.old_signature.as_ref(),
                    ],
                )
                .await
                .context("Could not update transactions")?;
        }

        transaction.commit().await?;

        Ok(())
    }
}
