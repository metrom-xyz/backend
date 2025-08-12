use anyhow::Context;
use metrom_commons::types::address::Address;
use tracing::Instrument;

use crate::db::native_u64_to_wrapped_u64;

use super::Db;

impl Db {
    pub async fn insert_metrom(
        &self,
        address: Address,
        version: u64,
        block_number: u64,
    ) -> anyhow::Result<()> {
        self.insert_transaction(version, block_number)
            .await
            .context("Could not insert transaction entity in the database")?;

        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO metroms(chain_id, \"address\", creation_block_number) VALUES ($1, $2, $3)",
                &[
                    &self.chain_id,
                    &address.as_slice(),
                    &native_u64_to_wrapped_u64(block_number)?,
                ],
            )
            .in_current_span()
            .await?;
        Ok(())
    }
}
