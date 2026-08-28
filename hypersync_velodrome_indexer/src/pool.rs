use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use anyhow::Context;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;
use tokio::{task::JoinHandle, time::sleep};
use tracing::{Instrument, error_span};

use crate::{
    db::Db, hypersync::RateLimitedHyperSyncClient, processor::EventsProcessor, types::ChainConfig,
    worker::PoolWorker,
};

pub(crate) type ChainState = (RateLimitedHyperSyncClient, ChainConfig, Arc<ChainAdapterClient>);

pub struct WorkerPool {
    db: Db,
    chains: Arc<HashMap<i32, ChainState>>,
    running: HashMap<(i32, Address), JoinHandle<()>>,
    poll_interval: Duration,
}

impl WorkerPool {
    pub fn new(
        db: Db,
        chains: Arc<HashMap<i32, ChainState>>,
        poll_interval_seconds: u64,
    ) -> Self {
        Self {
            db,
            chains,
            running: HashMap::new(),
            poll_interval: Duration::from_secs(poll_interval_seconds),
        }
    }

    pub async fn run(mut self) -> anyhow::Result<()> {
        loop {
            self.running.retain(|_, handle| !handle.is_finished());
            self.spawn_missing().await?;
            sleep(self.poll_interval).await;
        }
    }

    async fn spawn_missing(&mut self) -> anyhow::Result<()> {
        let mut seen: HashSet<(i32, Address)> = HashSet::new();
        for (chain_id, (hypersync, cfg, chain_adapter_client)) in self.chains.iter() {
            let pools = self.db.active_pools(*chain_id).await?;
            for state in pools {
                let key = (*chain_id, state.pool_address);
                seen.insert(key);
                if self.running.contains_key(&key) {
                    continue;
                }

                let processor = EventsProcessor::new(
                    *chain_id,
                    &self.db,
                    cfg.nft_position_manager_addresses.clone(),
                    cfg.tick_spacing_to_fee.clone(),
                    chain_adapter_client.clone(),
                )
                .await
                .with_context(|| {
                    format!(
                        "Could not initialize events processor for pool {} on chain {chain_id}",
                        state.pool_address
                    )
                })?;

                let worker = PoolWorker::new(
                    *chain_id,
                    state.clone(),
                    self.db.clone(),
                    hypersync.clone(),
                    processor,
                    cfg,
                )?;

                let span =
                    error_span!("pool-worker", chain = *chain_id, pool = %state.pool_address);
                let chain_id = *chain_id;
                let pool = state.pool_address;
                let handle = tokio::spawn(async move {
                    if let Err(err) = worker.run().instrument(span).await {
                        tracing::error!("Worker for pool {pool} on chain {chain_id} errored: {err:?}");
                    }
                });
                self.running.insert(key, handle);
            }
        }
        self.running.retain(|key, _| seen.contains(key));
        Ok(())
    }
}
