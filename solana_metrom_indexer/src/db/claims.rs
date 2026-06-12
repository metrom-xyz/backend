use anyhow::Context;
use carbon_core::transaction::TransactionMetadata;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use metrom_solana_indexer_sdk::utils::{get_instruction_id, native_u64_to_wrapped_u64};

use super::BatchDb;

impl BatchDb {
    #[allow(clippy::too_many_arguments)]
    pub async fn insert_claim_event(
        &self,
        chain_adapter_client: &ChainAdapterClient,
        chain_id: i32,
        transaction: &TransactionMetadata,
        instruction_index: u32,
        metrom_address: Address,
        campaign_id: [u8; 32],
        token_address: [u8; 32],
        amount: u64,
        receiver: [u8; 32],
    ) -> anyhow::Result<()> {
        self.insert_transaction(chain_id, transaction)
            .await
            .context("Could not insert transaction entity in the database")?;

        self.ensure_token_exists(chain_adapter_client, chain_id, token_address)
            .await
            .context("Could not ensure reward token exists in the database")?;

        self.0
            .execute(
                "INSERT INTO claim_events(
                    chain_id,
                    id,
                    transaction_hash,
                    metrom_address,
                    campaign_id,
                    token_address,
                    amount,
                    receiver
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6,
                    $7,
                    $8
                ) ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &get_instruction_id(transaction.slot, instruction_index),
                    &transaction.signature.as_ref(),
                    &metrom_address,
                    &campaign_id.as_ref(),
                    &token_address.as_ref(),
                    &native_u64_to_wrapped_u64(amount)?,
                    &receiver.as_ref(),
                ],
            )
            .await?;
        Ok(())
    }
}
