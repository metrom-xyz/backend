use std::collections::HashSet;

use anyhow::Context;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use super::BatchDb;

impl BatchDb {
    pub async fn ensure_token_exists(
        &self,
        chain_adapter_client: &ChainAdapterClient,
        chain_id: i32,
        address: [u8; 32],
    ) -> anyhow::Result<()> {
        let row = self
            .0
            .query_opt(
                "SELECT \"address\" FROM tokens WHERE chain_id = $1 AND \"address\" = $2",
                &[&chain_id, &address.as_ref()],
            )
            .await?;

        if row.is_some() {
            return Ok(());
        }

        let address: Address = address.into();
        let mut addresses = HashSet::new();
        addresses.insert(address);

        let token = chain_adapter_client
            .fetch_tokens_metadata(addresses)
            .await
            .with_context(|| {
                format!("Could not fetch token metadata from adapter for address {address}")
            })?
            .remove(&address)
            .with_context(|| {
                format!("Could not fetch token metadata from adapter for address {address}")
            })?;

        self.0
            .execute(
                "INSERT INTO tokens(chain_id, \"address\", symbol, \"name\", decimals)
                VALUES($1, $2, $3, $4, $5)
                ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &address,
                    &token.symbol,
                    &token.name,
                    &token.decimals,
                ],
            )
            .await
            .context("Could not insert token in the datdabase")?;

        Ok(())
    }
}
