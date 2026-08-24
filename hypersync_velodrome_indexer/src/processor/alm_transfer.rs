use alloy::primitives::I256;
use anyhow::Context;
use metrom_commons::types::address::Address;
use metrom_hypersync_indexer_sdk::traits::ProcessableEvent;

use crate::{batch_db::BatchDb, processor::EventsProcessor};

impl EventsProcessor {
    pub async fn handle_alm_transfer(
        &mut self,
        db: &mut BatchDb,
        event: &ProcessableEvent,
    ) -> anyhow::Result<()> {
        // The ALM LP-wrapper is an ERC20: `value` is non-indexed data, `from` and
        // `to` are the indexed topics. `value` shares tracked as strategy liquidity.
        let value = event
            .get_data_uint(0)
            .context("Could not get value in ALM transfer event")?;
        if value.is_zero() {
            return Ok(());
        }
        let value: I256 = value
            .try_into()
            .with_context(|| format!("Could not convert ALM share value {value} to I256"))?;

        let from = event
            .get_indexed_address(0)
            .context("Could not get from address in ALM transfer event")?;
        let to = event
            .get_indexed_address(1)
            .context("Could not get to address in ALM transfer event")?;

        let wrapper = event.address;

        if from == Address::ZERO_B160 {
            let pool = {
                let strategy = db
                    .get_alm_strategy_or_throw(&mut self.cache, wrapper)
                    .await?;
                strategy.apply_liquidity_delta(value);
                strategy.pool()
            };

            let position = db
                .get_or_create_alm_strategy_position(&mut self.cache, event, wrapper, to, pool)
                .await?;
            position.apply_liquidity_delta(value);
        } else if to == Address::ZERO_B160 {
            {
                let strategy = db
                    .get_alm_strategy_or_throw(&mut self.cache, wrapper)
                    .await?;
                strategy.apply_liquidity_delta(-value);
            }

            let position = db
                .get_alm_strategy_position_or_throw(&mut self.cache, wrapper, from)
                .await?;
            position.apply_liquidity_delta(-value);
        } else {
            let pool = db
                .get_alm_strategy_or_throw(&mut self.cache, wrapper)
                .await?
                .pool();

            {
                let from_position = db
                    .get_alm_strategy_position_or_throw(&mut self.cache, wrapper, from)
                    .await?;
                from_position.apply_liquidity_delta(-value);
            }

            let to_position = db
                .get_or_create_alm_strategy_position(&mut self.cache, event, wrapper, to, pool)
                .await?;
            to_position.apply_liquidity_delta(value);
        }

        Ok(())
    }
}
