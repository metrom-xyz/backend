use std::sync::Arc;

use alloy::primitives::U256;
use anyhow::Context;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use crate::utils::native_u64_to_wrapped_u64;

use super::Db;

impl Db {
    pub async fn get_all_pool_addresses(&self, chain_id: i32) -> anyhow::Result<Vec<Address>> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                "SELECT DISTINCT(id) AS id FROM pools WHERE chain_id = $1;",
                &[&chain_id],
            )
            .await?;

        let mut addresses = vec![];
        for row in rows {
            addresses.push(row.try_get("id")?);
        }

        Ok(addresses)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn insert_pool(
        &self,
        chain_id: i32,
        block_number: u64,
        chain_adapter_client: Arc<ChainAdapterClient>,
        address: Address,
        token_0: Address,
        token_1: Address,
        fee: U256,
        tick: i32,
        sqrt_price_x96: U256,
    ) -> anyhow::Result<()> {
        self.ensure_tokens_exist(chain_adapter_client, chain_id, vec![token_0, token_1])
            .await
            .context("Could not ensure token 0 and 1 exist in the database")?;

        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO pools(chain_id, id, token_0, token_1, fee)
                VALUES ($1, $2, $3, $4, $5)
                ON CONFLICT DO NOTHING",
                &[&chain_id, &address, &token_0, &token_1, &fee],
            )
            .await?;

        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO pool_versions(
                    chain_id,
                    pool_id,
                    block_number,
                    token_0_tvl,
                    token_1_tvl,
                    tick,
                    sqrt_price_x96,
                    liquidity
                ) VALUES ($1, $2, $3, 0, 0, $4, $5, 0)
                ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &address,
                    &native_u64_to_wrapped_u64(block_number)?,
                    &tick,
                    &sqrt_price_x96,
                ],
            )
            .await?;

        Ok(())
    }
}
