use alloy::primitives::U64;
use anyhow::Context;
use tracing::Instrument;

use crate::db::native_u64_to_wrapped_u64;

use super::Db;

impl Db {
    pub async fn insert_transaction(&self, version: u64, block_number: u64) -> anyhow::Result<()> {
        let block_number: U64 = block_number
            .try_into()
            .context("Could not convert u64 to U64")?;

        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO transactions(chain_id, version, block_number) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
                &[&self.chain_id, &native_u64_to_wrapped_u64(version)?, &block_number],
            )
            .in_current_span()
            .await?;

        Ok(())
    }
}
