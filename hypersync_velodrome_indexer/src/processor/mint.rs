use alloy::primitives::I256;
use anyhow::Context;
use metrom_hypersync_indexer_sdk::traits::ProcessableEvent;

use crate::{
    batch_db::BatchDb,
    processor::{DirectPositionKey, DirectPositionMetadata, EventsProcessor},
    utils::get_direct_position_id,
};

impl EventsProcessor {
    pub async fn handle_mint(
        &mut self,
        db: &mut BatchDb,
        event: &ProcessableEvent,
    ) -> anyhow::Result<()> {
        let pool_address = event.address;

        let owner = event
            .get_indexed_address(0)
            .context("Could not get owner in mint event")?;

        let lower_tick_idx = event
            .get_indexed_int(1)
            .context("Could not get lower tick in mint event")?;
        let lower_tick_idx: i32 = lower_tick_idx
            .try_into()
            .with_context(|| format!("Could not convert lower tick {lower_tick_idx} to i32"))?;

        let upper_tick_idx = event
            .get_indexed_int(2)
            .context("Could not get upper tick in mint event")?;
        let upper_tick_idx: i32 = upper_tick_idx
            .try_into()
            .with_context(|| format!("Could not convert upper tick {upper_tick_idx} to i32"))?;

        let liquidity = event
            .get_data_uint(1)
            .context("Could not get liquidity in mint event")?;
        let liquidity: I256 = liquidity
            .try_into()
            .with_context(|| format!("Could not convert liquidity value {liquidity} to I256"))?;

        let amount_0 = event
            .get_data_uint(2)
            .context("Could not get amount 0 in mint event")?;
        let amount_0: I256 = amount_0
            .try_into()
            .with_context(|| format!("Could not convert amount 0 value {amount_0} to I256"))?;

        let amount_1 = event
            .get_data_uint(3)
            .context("Could not get amount 1 in mint event")?;
        let amount_1: I256 = amount_1
            .try_into()
            .with_context(|| format!("Could not convert amount 1 value {amount_1} to I256"))?;

        {
            let pool = db
                .get_pool_or_throw(&mut self.cache, pool_address)
                .await
                .with_context(|| format!("Could not find pool with id {pool_address}"))?;

            pool.apply_token_0_tvl_delta(amount_0);
            pool.apply_token_1_tvl_delta(amount_1);

            if lower_tick_idx <= pool.tick() && upper_tick_idx > pool.tick() {
                pool.apply_liquidity_delta(liquidity);
            }
        }

        {
            let lower_tick = db
                .get_or_create_tick(&mut self.cache, event, pool_address, lower_tick_idx)
                .await?;

            lower_tick.apply_liquidity_gross_delta(liquidity);
            lower_tick.apply_liquidity_net_delta(liquidity);
        }

        {
            let upper_tick = db
                .get_or_create_tick(&mut self.cache, event, pool_address, upper_tick_idx)
                .await?;

            upper_tick.apply_liquidity_gross_delta(liquidity);
            upper_tick.apply_liquidity_net_delta(-liquidity);
        }

        if self.nft_position_manager_addresses.contains(&owner) {
            // this direct mint is linked with an NFT position mint
            self.tx_context.nft_direct_mints.insert(
                DirectPositionKey {
                    liquidity,
                    amount_0,
                    amount_1,
                },
                DirectPositionMetadata {
                    pool: pool_address,
                    lower_tick: lower_tick_idx,
                    upper_tick: upper_tick_idx,
                },
            );
        } else {
            let position_id = get_direct_position_id(owner, lower_tick_idx, upper_tick_idx);

            let position = db
                .get_or_create_position(
                    &mut self.cache,
                    event,
                    pool_address,
                    position_id,
                    lower_tick_idx,
                    upper_tick_idx,
                    None,
                )
                .await
                .with_context(|| {
                    format!("Could not get or create direct position with id {position_id}")
                })?;

            position.update_owner(owner);
            position.apply_liquidity_delta(liquidity);
        }

        Ok(())
    }
}
