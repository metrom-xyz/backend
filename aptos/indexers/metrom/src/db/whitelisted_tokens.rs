use alloy::primitives::U64;
use anyhow::Context;
use metrom_commons::types::address::Address;
use tracing::Instrument;

use super::Db;

impl Db {
    pub async fn upsert_whitelisted_token(
        &self,
        metrom_address: Address,
        token: Address,
        minimum_rate: U64,
        reward: bool,
    ) -> anyhow::Result<()> {
        self.ensure_tokens_exist(vec![token])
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
                &[&self.chain_id, &token, &metrom_address, &minimum_rate],
            )
            .in_current_span()
            .await?;

        Ok(())
    }
}
