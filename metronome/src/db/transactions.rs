use alloy::primitives::B256;
use thiserror::Error;
use tokio_postgres::types::Type;
use tracing::Instrument;

use crate::{
    db::{Db, ReadDbError, WriteDbError},
    types::transactions::{Transaction, UpdatedTransaction},
};

#[derive(Error, Debug)]
pub enum UpdateTransactionsError {
    #[error("Could not get database connection")]
    Connect(#[source] deadpool_postgres::PoolError),
    #[error("Could not initiate database transaction")]
    Transaction(#[source] tokio_postgres::Error),
    #[error("Could not delete stale transactions from the database")]
    DeleteTransactions(#[source] tokio_postgres::Error),
    #[error("Could not store new transactions into the database")]
    InsertTransactions(#[source] tokio_postgres::Error),
    #[error("Could not commit the update transaction to the database")]
    Commit(#[source] tokio_postgres::Error),
}

impl Db {
    pub async fn get_transactions_sorted_by_nonce_asc(
        &self,
        chain_id: i32,
    ) -> Result<Vec<Transaction>, ReadDbError> {
        let rows = self
            .0
            .get()
            .in_current_span()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT
                    hash,
                    nonce,
                    body,
                    broadcasted_at
                FROM transactions
                WHERE chain_id = $1
                ORDER BY nonce ASC",
                &[(&chain_id, Type::INT4)],
            )
            .in_current_span()
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut transactions = vec![];
        for row in rows.into_iter() {
            transactions.push(Transaction {
                hash: row.try_get("hash").map_err(ReadDbError::Extract)?,
                nonce: row.try_get("nonce").map_err(ReadDbError::Extract)?,
                body: row.try_get("body").map_err(ReadDbError::Extract)?,
                broadcasted_at: row
                    .try_get("broadcasted_at")
                    .map_err(ReadDbError::Extract)?,
            })
        }

        Ok(transactions)
    }

    pub async fn get_max_transactions_nonce(
        &self,
        chain_id: i32,
    ) -> Result<Option<i32>, ReadDbError> {
        let rows = self
            .0
            .get()
            .in_current_span()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT MAX(nonce) AS nonce FROM transactions WHERE chain_id = $1",
                &[(&chain_id, Type::INT4)],
            )
            .in_current_span()
            .await
            .map_err(ReadDbError::Fetch)?;

        Ok(if let Some(row) = rows.first() {
            row.try_get("nonce").map_err(ReadDbError::Extract)?
        } else {
            None
        })
    }

    pub async fn insert_transaction(
        &self,
        chain_id: i32,
        tx: Transaction,
    ) -> Result<(), WriteDbError> {
        self.0
            .get()
            .in_current_span()
            .await
            .map_err(WriteDbError::Connect)?
            .execute(
                "INSERT INTO transactions(chain_id, hash, nonce, body, broadcasted_at)
                VALUES ($1, $2, $3, $4, $5)",
                &[&chain_id, &tx.hash, &tx.nonce, &tx.body, &tx.broadcasted_at],
            )
            .in_current_span()
            .await
            .map_err(WriteDbError::Write)?;

        Ok(())
    }

    pub async fn update_transactions(
        &self,
        chain_id: i32,
        deletable_transaction_hashes: Vec<B256>,
        updated_transaction: Option<UpdatedTransaction>,
    ) -> Result<(), UpdateTransactionsError> {
        let mut client = self
            .0
            .get()
            .in_current_span()
            .await
            .map_err(UpdateTransactionsError::Connect)?;
        let transaction = client
            .transaction()
            .in_current_span()
            .await
            .map_err(UpdateTransactionsError::Transaction)?;

        transaction
            .execute(
                "DELETE FROM transactions WHERE chain_id = $1 AND hash IN (SELECT UNNEST($2::BYTEA[]))",
                &[
                    &chain_id,
                    &deletable_transaction_hashes
                ],
            )
            .in_current_span().await
            .map_err(UpdateTransactionsError::DeleteTransactions)?;

        if let Some(updated_transaction) = updated_transaction {
            transaction
                .execute(
                    "UPDATE transactions
                    SET hash = $1, body = $2, broadcasted_at = $3
                    WHERE chain_id = $4 AND hash = $5",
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
                .map_err(UpdateTransactionsError::DeleteTransactions)?;
        }

        transaction
            .commit()
            .in_current_span()
            .await
            .map_err(UpdateTransactionsError::Commit)?;

        Ok(())
    }
}
