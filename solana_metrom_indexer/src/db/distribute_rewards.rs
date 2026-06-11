use anyhow::Context;
use carbon_core::transaction::TransactionMetadata;
use metrom_commons::types::address::Address;

use metrom_solana_indexer_sdk::utils::get_instruction_id;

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
                    transaction_hash,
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
                ) ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &get_instruction_id(transaction.slot, instruction_index),
                    &transaction.signature.as_ref(),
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
