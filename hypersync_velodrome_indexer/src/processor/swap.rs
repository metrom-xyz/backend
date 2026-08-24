use alloy::primitives::I256;
use anyhow::Context;
use metrom_hypersync_indexer_sdk::traits::ProcessableEvent;

use crate::{batch_db::BatchDb, processor::EventsProcessor, utils::fee_adjusted_amount};

impl EventsProcessor {
    pub async fn handle_swap(
        &mut self,
        db: &mut BatchDb,
        event: &ProcessableEvent,
    ) -> anyhow::Result<()> {
        let pool_address = event.address;

        let amount_0 = event
            .get_data_int(0)
            .context("Could not get amount 0 in swap event")?;

        let amount_1 = event
            .get_data_int(1)
            .context("Could not get amount 1 in swap event")?;

        let sqrt_price_x96 = event
            .get_data_uint(2)
            .context("Could not get sqrt price x96 in swap event")?;

        let liquidity = event
            .get_data_uint(3)
            .context("Could not get liquidity in swap event")?;
        let liquidity: I256 = liquidity
            .try_into()
            .with_context(|| format!("Could not convert liquidity value {liquidity} to I256"))?;

        let tick = event
            .get_data_int(4)
            .context("Could not get tick in swap event")?;
        let tick = tick
            .try_into()
            .with_context(|| format!("Could not convert tick {tick} to i32"))?;

        let pool = db
            .get_pool_or_throw(&mut self.cache, pool_address)
            .await
            .with_context(|| {
                format!("Could not find pool with id {pool_address} in the database")
            })?;

        let amount_0 = fee_adjusted_amount(amount_0, pool.fee());
        let amount_1 = fee_adjusted_amount(amount_1, pool.fee());

        pool.apply_token_0_tvl_delta(amount_0);
        pool.apply_token_1_tvl_delta(amount_1);

        pool.update_liquidity(liquidity);
        pool.update_tick(tick);
        pool.update_sqrt_price_x96(sqrt_price_x96);

        Ok(())
    }
}
