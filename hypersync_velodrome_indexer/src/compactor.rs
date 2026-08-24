use std::{collections::HashMap, sync::Arc, time::Duration};

use chrono::{Duration as ChronoDuration, Utc};
use tokio::time::sleep;

use crate::{db::Db, hypersync::RateLimitedHyperSyncClient, types::ChainConfig};

pub struct Compactor {
    db: Db,
    chains: Arc<HashMap<i32, (RateLimitedHyperSyncClient, ChainConfig)>>,
    run_interval: Duration,
    task_retention: ChronoDuration,
}

impl Compactor {
    pub fn new(
        db: Db,
        chains: Arc<HashMap<i32, (RateLimitedHyperSyncClient, ChainConfig)>>,
        run_interval_seconds: u64,
        task_retention_seconds: i64,
    ) -> Self {
        Self {
            db,
            chains,
            run_interval: Duration::from_secs(run_interval_seconds),
            task_retention: ChronoDuration::seconds(task_retention_seconds),
        }
    }

    // Deliberately conservative for Velodrome CL: we only prune long-expired
    // indexing_tasks (registration records). Pool/tick/position version history
    // is the reconstructable liquidity state and is never pruned here.
    pub async fn run(self) -> anyhow::Result<()> {
        loop {
            let retention_cutoff = Utc::now().naive_utc() - self.task_retention;
            for chain_id in self.chains.keys() {
                let deleted = self.db.delete_stale_tasks(*chain_id, retention_cutoff).await?;
                if deleted > 0 {
                    tracing::info!(
                        "Compaction tick on chain {chain_id}: deleted {deleted} stale tasks (retention cutoff {retention_cutoff})"
                    );
                }
            }
            sleep(self.run_interval).await;
        }
    }
}
