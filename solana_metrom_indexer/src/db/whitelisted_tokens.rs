use anyhow::Context;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use metrom_solana_indexer_sdk::utils::native_u64_to_wrapped_u64;

use super::BatchDb;

impl BatchDb {
    pub async fn upsert_whitelisted_token(
        &self,
        chain_adapter_client: &ChainAdapterClient,
        chain_id: i32,
        metrom_address: Address,
        token: [u8; 32],
        minimum_rate: u64,
        reward: bool,
    ) -> anyhow::Result<()> {
        self.ensure_token_exists(chain_adapter_client, chain_id, token)
            .await
            .context("Could not ensure whitelisted reward token existed")?;

        self.0
            .execute(
                &format!(
                    "INSERT INTO {}(chain_id, \"address\", metrom_address, minimum_rate)
                    VALUES ($1, $2, $3, $4)
                    ON CONFLICT (chain_id, \"address\")
                    DO UPDATE
                    SET minimum_rate = EXCLUDED.minimum_rate",
                    if reward {
                        "whitelisted_reward_tokens"
                    } else {
                        "whitelisted_fee_tokens"
                    }
                ),
                &[
                    &chain_id,
                    &token.as_ref(),
                    &metrom_address,
                    &native_u64_to_wrapped_u64(minimum_rate)?,
                ],
            )
            .await?;

        Ok(())
    }
}
