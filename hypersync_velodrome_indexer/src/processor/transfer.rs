use alloy::primitives::B256;
use anyhow::Context;
use metrom_commons::types::address::Address;
use metrom_hypersync_indexer_sdk::traits::ProcessableEvent;

use crate::{batch_db::BatchDb, processor::EventsProcessor};

impl EventsProcessor {
    pub async fn handle_transfer(
        &mut self,
        db: &mut BatchDb,
        event: &ProcessableEvent,
    ) -> anyhow::Result<()> {
        let from = event
            .get_indexed_address(0)
            .context("Could not get from address in transfer event")?;

        let to = event
            .get_indexed_address(1)
            .context("Could not get to address in transfer event")?;

        let token_id: B256 = event
            .get_indexed_uint(2)
            .context("Could not get token id in transfer event")?
            .into();

        if from == Address::ZERO_B160 {
            self.tx_context
                .nft_mints
                .insert((event.address, token_id), to);
        } else {
            // JIT: unknown position → inactive pool, skip the owner update.
            let Some(position) = db
                .get_nft_position(&mut self.cache, event.address, token_id)
                .await
                .with_context(|| format!("Could not fetch NFT position with id {token_id}"))?
            else {
                return Ok(());
            };
            position.update_owner(to);
        }

        Ok(())
    }
}
