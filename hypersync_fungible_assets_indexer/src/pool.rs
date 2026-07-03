use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use metrom_commons::types::address::Address;
use tokio::{task::JoinHandle, time::sleep};
use tracing::{Instrument, error_span};

use crate::{
    db::Db,
    hypersync::RateLimitedHyperSyncClient,
    types::ChainConfig,
    worker::TokenWorker,
};

pub struct WorkerPool {
    db: Db,
    chains: Arc<HashMap<i32, (RateLimitedHyperSyncClient, ChainConfig)>>,
    running: HashMap<(i32, Address), JoinHandle<()>>,
    poll_interval: Duration,
}

impl WorkerPool {
    pub fn new(
        db: Db,
        chains: Arc<HashMap<i32, (RateLimitedHyperSyncClient, ChainConfig)>>,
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
        for (chain_id, (hypersync, cfg)) in self.chains.iter() {
            let tokens = self.db.active_tokens(*chain_id).await?;
            for state in tokens {
                let key = (*chain_id, state.token);
                seen.insert(key);
                if self.running.contains_key(&key) {
                    continue;
                }
                let worker = TokenWorker::new(
                    *chain_id,
                    state.clone(),
                    self.db.clone(),
                    hypersync.clone(),
                    cfg.blocks_interval,
                    cfg.poll_interval_seconds,
                    cfg.campaign_cooldown_seconds,
                )?;
                let span = error_span!("token-worker", chain = *chain_id, token = %state.token);
                let chain_id = *chain_id;
                let token = state.token;
                let handle = tokio::spawn(async move {
                    if let Err(err) = worker.run().instrument(span).await {
                        tracing::error!(chain_id, %token, ?err, "worker errored");
                    }
                });
                self.running.insert(key, handle);
            }
        }
        self.running.retain(|key, _| seen.contains(key));
        Ok(())
    }
}
