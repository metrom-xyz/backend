use alloy::primitives::{B256, I256};
use anyhow::Context;
use metrom_hypersync_indexer_sdk::traits::ProcessableEvent;

use crate::{batch_db::BatchDb, processor::EventsProcessor};

impl EventsProcessor {
    pub async fn handle_decrease_liquidity(
        &mut self,
        db: &mut BatchDb,
        event: &ProcessableEvent,
    ) -> anyhow::Result<()> {
        let token_id: B256 = event
            .get_indexed_uint(0)
            .context("Could not get token id in decrease liquidity event")?
            .into();

        let liquidity = event
            .get_data_uint(0)
            .context("Could not get liquidity in decrease liquidity event")?;
        let liquidity: I256 = liquidity
            .try_into()
            .with_context(|| format!("Could not convert liquidity value {liquidity} to I256"))?;

        // JIT: an unknown NFT position belongs to a pool we are not indexing
        // (its `IncreaseLiquidity` was skipped) — drop the delta.
        let Some(position) = db
            .get_nft_position(&mut self.cache, event.address, token_id)
            .await
            .with_context(|| {
                format!("Could not fetch NFT position with id {token_id} from the database")
            })?
        else {
            return Ok(());
        };

        position.apply_liquidity_delta(-liquidity);

        Ok(())
    }
}
