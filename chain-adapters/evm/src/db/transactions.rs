use alloy::primitives::B256;
use anyhow::Context;
use metrom_commons::types::chain_type::ChainType;
use tokio_postgres::types::Type;
use tracing::Instrument;

use crate::{
    db::Db,
    types::transactions::{Transaction, UpdatedTransaction},
};

impl Db {
    #[allow(unused)]
    pub async fn get_transactions_sorted_by_nonce_asc(
        &self,
        chain_id: i32,
    ) -> anyhow::Result<Vec<Transaction>> {
        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT
                    hash,
                    nonce,
                    body,
                    broadcasted_at
                FROM transactions
                WHERE chain_type = 'evm' AND chain_id = $1
                ORDER BY nonce ASC",
                &[(&chain_id, Type::INT4)],
            )
            .in_current_span()
            .await?;

        let mut transactions = vec![];
        for row in rows.into_iter() {
            transactions.push(Transaction {
                hash: row.try_get("hash")?,
                nonce: row.try_get("nonce")?,
                body: row.try_get("body")?,
                broadcasted_at: row.try_get("broadcasted_at")?,
            })
        }

        Ok(transactions)
    }

    #[allow(unused)]
    pub async fn get_max_transactions_nonce(&self, chain_id: i32) -> anyhow::Result<Option<i32>> {
        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT MAX(nonce) AS nonce FROM transactions WHERE chain_type = 'evm' AND chain_id = $1",
                &[(&chain_id, Type::INT4)],
            )
            .in_current_span()
            .await?;

        Ok(if let Some(row) = rows.first() {
            row.try_get("nonce")?
        } else {
            None
        })
    }

    #[allow(unused)]
    pub async fn insert_transaction(&self, chain_id: i32, tx: Transaction) -> anyhow::Result<()> {
        self.0
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO transactions(chain_type, chain_id, hash, nonce, body, broadcasted_at)
                VALUES ('evm', $1, $2, $3, $4, $5)",
                &[&chain_id, &tx.hash, &tx.nonce, &tx.body, &tx.broadcasted_at],
            )
            .in_current_span()
            .await?;

        Ok(())
    }

    #[allow(unused)]
    pub async fn update_transactions(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        deletable_transaction_hashes: Vec<B256>,
        updated_transaction: Option<UpdatedTransaction>,
    ) -> anyhow::Result<()> {
        let mut client = self.0.get().in_current_span().await?;
        let transaction = client.transaction().in_current_span().await?;

        transaction
            .execute(
                "DELETE FROM transactions WHERE chain_type = 'evm' AND chain_id = $1 AND hash IN (SELECT UNNEST($2::BYTEA[]))",
                &[
                    &chain_id,
                    &deletable_transaction_hashes
                ],
            )
            .in_current_span().await
            .context("Could not delete confirmed transactions")?;

        if let Some(updated_transaction) = updated_transaction {
            transaction
                .execute(
                    "UPDATE transactions
                    SET hash = $1, body = $2, broadcasted_at = $3
                    WHERE chain_type = 'evm' AND chain_id = $4 AND hash = $5",
                    &[
                        &updated_transaction.new_hash,
                        &updated_transaction.new_body,
                        &updated_transaction.new_broadcasted_at,
                        &chain_id,
                        &updated_transaction.old_hash,
                    ],
                )
                .in_current_span()
                .await
                .context("Could not update transactions")?;
        }

        transaction.commit().in_current_span().await?;

        Ok(())
    }
}
