use aptos_indexer_processor_sdk::{
    common_steps::ProcessorStatusSaver, types::transaction_context::TransactionContext,
    utils::errors::ProcessorError,
};
use chrono::DateTime;
use tracing::Instrument;

use crate::db::Db;

pub struct CheckpointSaver {
    pub chain_id: i32,
    pub db: Db,
}

impl CheckpointSaver {
    pub fn new(chain_id: i32, db: Db) -> Self {
        Self { chain_id, db }
    }
}

#[async_trait::async_trait]
impl ProcessorStatusSaver for CheckpointSaver {
    async fn save_processor_status(
        &self,
        last_success_batch: &TransactionContext<()>,
    ) -> Result<(), ProcessorError> {
        let last_success_version = last_success_batch.metadata.end_version;

        let last_transaction_timestamp = if let Some(ref timestamp) =
            last_success_batch.metadata.end_transaction_timestamp
        {
            Some(
                DateTime::from_timestamp(timestamp.seconds, timestamp.nanos as u32).ok_or(
                    ProcessorError::ProcessError {
                        message: format!(
                            "Could not convert last transaction timestamp with seconds {} and nanos {} to chrono::DateTime",
                            timestamp.seconds,
                            timestamp.nanos,
                        ),
                    },
                )?.naive_utc(),
            )
        } else {
            None
        };

        self.db
            .update_checkpoint(
                self.chain_id,
                last_success_version,
                last_transaction_timestamp,
            )
            .in_current_span()
            .await
            .map_err(|err| ProcessorError::ProcessError {
                message: format!(
                    "Could not insert or update checkpoint for chain with id {}: {:?}",
                    self.chain_id, err
                ),
            })?;

        Ok(())
    }
}
