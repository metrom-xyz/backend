use anyhow::Context;
use metrom_hypersync_indexer_sdk::traits::ProcessableEvent;

use crate::{batch_db::BatchDb, processor::EventsProcessor};

impl EventsProcessor {
    pub async fn handle_initialized(
        &mut self,
        db: &mut BatchDb,
        event: &ProcessableEvent,
    ) -> anyhow::Result<()> {
        let address = event.address;

        let sqrt_price_x96 = event
            .get_data_uint(0)
            .context("Could not get sqrt price x96 in pool initialized event")?;

        let tick = event
            .get_data_int(1)
            .context("Could not get tick in pool initialized event")?;
        let tick: i32 = tick
            .try_into()
            .with_context(|| format!("Could not convert tick value {tick} to i32"))?;

        let Some(pool) = db
            .get_pool(&mut self.cache, address)
            .await
            .with_context(|| format!("Could not fetch pool with id {address}"))?
        else {
            tracing::debug!(
                "Skipping Initialize for not-yet-created pool {address}; tick set by the first Swap"
            );
            return Ok(());
        };

        pool.update_tick(tick);
        pool.update_sqrt_price_x96(sqrt_price_x96);

        Ok(())
    }
}
