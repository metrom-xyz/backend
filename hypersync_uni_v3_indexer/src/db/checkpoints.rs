use alloy::primitives::U64;
use chrono::Utc;

use crate::utils::native_u64_to_wrapped_u64;

use super::Db;

impl Db {
    pub async fn get_latest_indexed_block(&self, chain_id: i32) -> anyhow::Result<Option<u64>> {
        let maybe_row = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT last_success_block_number FROM checkpoints WHERE chain_id = $1",
                &[&chain_id],
            )
            .await?;
        if let Some(row) = maybe_row {
            let block: U64 = row.try_get("last_success_block_number")?;
            let block: u64 = block.try_into().unwrap(); //safe to unwrap
            Ok(Some(block))
        } else {
            Ok(None)
        }
    }

    pub async fn update_checkpoint(
        &self,
        chain_id: i32,
        last_success_block_number: u64,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO checkpoints(
                    chain_id,
                    last_success_block_number,
                    last_updated
                ) VALUES ($1, $2, $3)
                ON CONFLICT (chain_id)
                DO UPDATE
                SET
                    last_success_block_number = EXCLUDED.last_success_block_number,
                    last_updated = EXCLUDED.last_updated",
                &[
                    &chain_id,
                    &native_u64_to_wrapped_u64(last_success_block_number)?,
                    &Utc::now().naive_utc(),
                ],
            )
            .await?;
        Ok(())
    }
}
