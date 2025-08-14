use std::sync::Arc;

use alloy::primitives::U64;
use anyhow::Context;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;
use tracing::Instrument;

use super::Db;

impl Db {
    pub async fn upsert_whitelisted_token(
        &self,
        chain_adapter_client: Arc<ChainAdapterClient>,
        chain_id: i32,
        metrom_address: Address,
        token: Address,
        minimum_rate: U64,
        reward: bool,
    ) -> anyhow::Result<()> {
        self.ensure_tokens_exist(chain_adapter_client, chain_id, vec![token])
            .in_current_span()
            .await
            .context("Could not ensure whitelisted reward token existed")?;

        self.pool
            .get()
            .in_current_span()
            .await?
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
                &[&chain_id, &token, &metrom_address, &minimum_rate],
            )
            .in_current_span()
            .await?;

        Ok(())
    }
}
