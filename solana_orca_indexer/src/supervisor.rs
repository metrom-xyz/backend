use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use carbon_core::pipeline::Pipeline;
use carbon_log_metrics::LogMetrics;
use carbon_orca_whirlpool_decoder::OrcaWhirlpoolDecoder;
use chrono::Duration as ChronoDuration;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;
use metrom_solana_indexer_sdk::{datasource::SignatureDatasource, utils::SharedRateLimiter};
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_pubkey::Pubkey;
use tokio::{task::JoinHandle, time::sleep};
use tokio_util::sync::CancellationToken;
use tracing::{Instrument, error_span};

use crate::{
    bootstrap::bootstrap_pool,
    db::Db,
    processor::{OrcaBlockDetailsProcessor, OrcaInstructionProcessor},
};

pub struct ChainState {
    pub datasource_rpc: Arc<RpcClient>,
    pub datasource_limiter: SharedRateLimiter,
    pub datasource_poll_interval: Duration,
    pub reads_rpc: Arc<RpcClient>,
    pub reads_limiter: SharedRateLimiter,
    pub chain_adapter_client: ChainAdapterClient,
}

pub struct Supervisor {
    db: Db,
    chains: HashMap<i32, ChainState>,
    running: HashMap<(i32, Address), (JoinHandle<()>, CancellationToken)>,
    poll_interval: Duration,
    cooldown: ChronoDuration,
    lead: ChronoDuration,
}

impl Supervisor {
    pub fn new(
        db: Db,
        chains: HashMap<i32, ChainState>,
        poll_interval_seconds: u64,
        cooldown_seconds: i64,
        lead_seconds: i64,
    ) -> Self {
        Self {
            db,
            chains,
            running: HashMap::new(),
            poll_interval: Duration::from_secs(poll_interval_seconds),
            cooldown: ChronoDuration::seconds(cooldown_seconds),
            lead: ChronoDuration::seconds(lead_seconds),
        }
    }

    pub async fn run(mut self) -> anyhow::Result<()> {
        tracing::info!(
            poll_interval_secs = self.poll_interval.as_secs(),
            "Supervisor loop started"
        );
        loop {
            if let Err(err) = self.reconcile().await {
                tracing::error!(?err, "Supervisor reconcile failed");
            }
            sleep(self.poll_interval).await;
        }
    }

    async fn reconcile(&mut self) -> anyhow::Result<()> {
        let mut should_run: HashSet<(i32, Address)> = HashSet::new();
        for chain_id in self.chains.keys().copied().collect::<Vec<_>>() {
            let active = self.db.active_pools(chain_id).await?;
            tracing::info!(
                chain_id,
                active = active.len(),
                running = self.running.len(),
                "Reconciling"
            );
            for pool in active {
                if self
                    .db
                    .pool_is_expired(chain_id, pool, self.cooldown)
                    .await?
                {
                    tracing::info!(chain_id, %pool, "Pausing pool; all campaigns expired");
                    self.db.mark_paused(chain_id, pool).await?;
                    continue;
                }
                if self
                    .db
                    .pool_should_index(chain_id, pool, self.cooldown, self.lead)
                    .await?
                {
                    should_run.insert((chain_id, pool));
                } else {
                    tracing::debug!(chain_id, %pool, "Not yet in indexing window; deferring");
                }
            }
        }

        self.running.retain(|key, (handle, cancel)| {
            if should_run.contains(key) && !handle.is_finished() {
                true
            } else {
                cancel.cancel();
                false
            }
        });

        let mut spawned = Vec::new();
        for key in &should_run {
            if self.running.contains_key(key) {
                continue;
            }
            let (chain_id, pool) = *key;
            let state = &self.chains[&chain_id];
            let cancel = CancellationToken::new();
            tracing::info!(chain_id, %pool, "Spawning pool pipeline");
            match self.spawn_pool(chain_id, pool, state, cancel.clone()).await {
                Ok(handle) => {
                    tracing::info!(chain_id, %pool, "Pool pipeline spawned");
                    spawned.push((*key, handle, cancel));
                }
                Err(err) => tracing::error!(chain_id, %pool, ?err, "Could not spawn pool pipeline"),
            }
        }
        for (key, handle, cancel) in spawned {
            self.running.insert(key, (handle, cancel));
        }

        Ok(())
    }

    async fn spawn_pool(
        &self,
        chain_id: i32,
        pool: Address,
        state: &ChainState,
        cancel: CancellationToken,
    ) -> anyhow::Result<JoinHandle<()>> {
        let pubkey = Pubkey::new_from_array(pool.as_slice().try_into()?);

        let start_slot = match self.db.get_pool_checkpoint(chain_id, pool).await? {
            Some(slot) if slot > 0 => slot,
            _ => {
                bootstrap_pool(
                    &self.db,
                    &state.chain_adapter_client,
                    &state.reads_rpc,
                    &state.reads_limiter,
                    chain_id,
                    &pubkey,
                )
                .await?
            }
        };

        let db = Arc::new(self.db.clone());
        let mut pipeline = Pipeline::builder()
            .datasource(SignatureDatasource::new(
                state.datasource_rpc.clone(),
                pubkey,
                start_slot,
                state.datasource_limiter.clone(),
                state.datasource_poll_interval,
            ))
            .instruction(
                OrcaWhirlpoolDecoder,
                OrcaInstructionProcessor::new(chain_id, pool, db.clone(), cancel.clone()),
            )
            .block_details(OrcaBlockDetailsProcessor::new(
                chain_id,
                pool,
                db,
                cancel.clone(),
            ))
            .metrics(Arc::new(LogMetrics::new()))
            .datasource_cancellation_token(cancel)
            .build()?;

        let span = error_span!("orca-pool", chain = chain_id, %pool);
        let handle = tokio::spawn(async move {
            if let Err(err) = pipeline.run().instrument(span).await {
                tracing::error!(?err, "Orca pool pipeline errored");
            }
        });
        Ok(handle)
    }
}
