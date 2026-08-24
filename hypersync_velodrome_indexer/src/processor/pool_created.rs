use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::types::address::Address;
use metrom_hypersync_indexer_sdk::traits::ProcessableEvent;

use crate::{batch_db::BatchDb, processor::EventsProcessor};

impl EventsProcessor {
    pub async fn handle_pool_created(
        &mut self,
        db: &mut BatchDb,
        event: &ProcessableEvent,
    ) -> anyhow::Result<()> {
        let token_0 = event
            .get_indexed_address(0)
            .context("Could not parse token 0 address in pool created event")?;

        let token_1: Address = event
            .get_indexed_address(1)
            .context("Could not parse token 0 address in pool created event")?;

        let tick_spacing = event
            .get_indexed_int(2)
            .context("Could not parse tick spacing in pool created event")?;
        let tick_spacing: i32 = tick_spacing
            .try_into()
            .with_context(|| format!("Could not convert tick spacing {tick_spacing} to i32"))?;
        let fee = self
            .tick_spacing_to_fee
            .get(&tick_spacing)
            .copied()
            .unwrap_or(0);

        let address: Address = event
            .get_data_address(0)
            .context("Could not parse pool address in pool created event")?;

        db.ensure_tokens_exist(&self.chain_adapter_client, vec![token_0, token_1])
            .await
            .with_context(|| {
                format!("Could not ensure tokens exist for pool {address} tokens")
            })?;

        db.create_pool(
            &mut self.cache,
            event,
            address,
            token_0,
            token_1,
            fee,
            0,
            U256::ZERO,
        )
        .await
        .with_context(|| format!("Could not insert pool with address {address}"))?;

        self.cache.add_pool_address(address);

        Ok(())
    }
}
