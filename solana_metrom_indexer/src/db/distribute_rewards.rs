use anyhow::Context;
use carbon_core::transaction::TransactionMetadata;
use metrom_commons::types::address::Address;

use crate::utils::{get_instruction_id, native_u64_to_wrapped_u64};

use super::BatchDb;

impl BatchDb {
    #[allow(clippy::too_many_arguments)]
    pub async fn insert_distribute_reward_event(
        &self,
        chain_id: i32,
        transaction: &TransactionMetadata,
        instruction_index: u32,
        metrom_address: Address,
        campaign_id: [u8; 32],
        root: [u8; 32],
        data_hash: [u8; 32],
    ) -> anyhow::Result<()> {
        self.insert_transaction(chain_id, transaction)
            .await
            .context("Could not insert transaction entity in the database")?;

        self.0
            .execute(
                "INSERT INTO distribute_reward_events(
                    chain_id,
                    id,
                    transaction_version,
                    metrom_address,
                    campaign_id,
                    \"root\",
                    data_hash
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6,
                    $7
                )",
                &[
                    &chain_id,
                    &get_instruction_id(transaction.slot, instruction_index),
                    &native_u64_to_wrapped_u64(transaction.slot)?,
                    &metrom_address,
                    &campaign_id.as_ref(),
                    &root.as_ref(),
                    &data_hash.as_ref(),
                ],
            )
            .await?;
        Ok(())
    }
}
