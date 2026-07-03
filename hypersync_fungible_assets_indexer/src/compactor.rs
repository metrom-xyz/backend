use std::{collections::HashMap, sync::Arc, time::Duration};

use chrono::{Duration as ChronoDuration, Utc};
use tokio::time::sleep;

use crate::{db::Db, hypersync::RateLimitedHyperSyncClient, types::ChainConfig};

pub struct Compactor {
    db: Db,
    chains: Arc<HashMap<i32, (RateLimitedHyperSyncClient, ChainConfig)>>,
    run_interval: Duration,
}

impl Compactor {
    pub fn new(
        db: Db,
        chains: Arc<HashMap<i32, (RateLimitedHyperSyncClient, ChainConfig)>>,
        run_interval_seconds: u64,
    ) -> Self {
        Self {
            db,
            chains,
            run_interval: Duration::from_secs(run_interval_seconds),
        }
    }

    pub async fn run(self) -> anyhow::Result<()> {
        loop {
            for (chain_id, (_, cfg)) in self.chains.iter() {
                let cooldown = ChronoDuration::seconds(cfg.campaign_cooldown_seconds);
                let relevance_cutoff = Utc::now().naive_utc() - cooldown;
                let pruned = self
                    .db
                    .compact_transfers(*chain_id, relevance_cutoff)
                    .await?;
                let stale = self
                    .db
                    .delete_stale_tasks(*chain_id, relevance_cutoff)
                    .await?;
                if pruned > 0 || stale > 0 {
                    tracing::info!(
                        chain_id,
                        pruned_transfers = pruned,
                        deleted_tasks = stale,
                        "compaction tick"
                    );
                }
            }
            sleep(self.run_interval).await;
        }
    }
}
