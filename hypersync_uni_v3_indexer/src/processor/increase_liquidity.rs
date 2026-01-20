use alloy::primitives::{B256, I256};
use anyhow::Context;
use metrom_hypersync_indexer_sdk::traits::ProcessableEvent;

use crate::{
    batch_db::BatchDb,
    processor::{DirectPositionKey, EventsProcessor},
};

impl EventsProcessor {
    pub async fn handle_increase_liquidity(
        &mut self,
        db: &mut BatchDb,
        event: &ProcessableEvent,
    ) -> anyhow::Result<()> {
        let token_id: B256 = event
            .get_indexed_uint(0)
            .context("Could not get token id in increase liquidity event")?
            .into();

        let liquidity = event
            .get_data_uint(0)
            .context("Could not get liquidity in increase liquidity event")?;
        let liquidity: I256 = liquidity
            .try_into()
            .with_context(|| format!("Could not convert liquidity value {liquidity} to I256"))?;

        let amount_0 = event
            .get_data_uint(1)
            .context("Could not get amount 0 in increase liquidity event")?;
        let amount_0: I256 = amount_0
            .try_into()
            .with_context(|| format!("Could not convert amount 0 value {amount_0} to I256"))?;

        let amount_1 = event
            .get_data_uint(2)
            .context("Could not get amount 1 in increase liquidity event")?;
        let amount_1: I256 = amount_1
            .try_into()
            .with_context(|| format!("Could not convert amount 1 value {amount_1} to I256"))?;

        let underlying_position_metadata = self
            .tx_context
            .nft_direct_mints
            .remove(&DirectPositionKey {
                liquidity,
                amount_0,
                amount_1,
            })
            .with_context(|| {
                format!("No underlying position information for NFT position with id {token_id}")
            })?;

        let owner = self.tx_context.nft_mints.remove(&token_id);

        let position = db
            .get_or_create_position(
                &mut self.cache,
                &event,
                underlying_position_metadata.pool,
                token_id,
                underlying_position_metadata.lower_tick,
                underlying_position_metadata.upper_tick,
                false,
            )
            .await
            .with_context(|| format!("Could not get or create NFT position with id {token_id}"))?;

        if let Some(owner) = owner {
            position.update_owner(owner);
        }

        position.apply_liquidity_delta(liquidity);

        Ok(())
    }
}
