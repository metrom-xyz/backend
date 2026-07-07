use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, Result};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;
use metrom_sui_indexer_sdk::{
    config::DbConfig,
    graphql::SuiGraphqlClient,
    indexer::{IndexerConfig, build_indexer},
};
use sui_indexer_alt_framework::pipeline::sequential::SequentialConfig;
use tokio::{sync::RwLock, time::sleep};
use tokio_util::sync::CancellationToken;

use crate::{MIGRATIONS, bootstrap::bootstrap_pool, db::Db, processor::CetusHandler};

#[derive(Default)]
pub struct Shared {
    pub active: RwLock<HashSet<Address>>,
    pub floors: RwLock<HashMap<Address, i64>>,
}

pub struct Supervisor {
    chain_id: i32,
    cetus_package_id: Address,
    cetus_upgrade_package_ids: Vec<Address>,
    cetus_farms_package_id: Address,
    db: Db,
    client: Arc<SuiGraphqlClient>,
    chain_adapter: ChainAdapterClient,
    db_config: DbConfig,
    remote_store_url: Option<String>,
    rpc_api_url: String,
    reconcile_interval: Duration,
    activation_lead: Duration,
    campaign_cooldown: Duration,
    shared: Arc<Shared>,
    running: Option<CancellationToken>,
}

impl Supervisor {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        chain_id: i32,
        cetus_package_id: Address,
        cetus_upgrade_package_ids: Vec<Address>,
        cetus_farms_package_id: Address,
        db: Db,
        client: Arc<SuiGraphqlClient>,
        chain_adapter: ChainAdapterClient,
        db_config: DbConfig,
        remote_store_url: Option<String>,
        rpc_api_url: String,
        reconcile_interval: Duration,
        activation_lead: Duration,
        campaign_cooldown: Duration,
        shared: Arc<Shared>,
    ) -> Self {
        Self {
            chain_id,
            cetus_package_id,
            cetus_upgrade_package_ids,
            cetus_farms_package_id,
            db,
            client,
            chain_adapter,
            db_config,
            remote_store_url,
            rpc_api_url,
            reconcile_interval,
            activation_lead,
            campaign_cooldown,
            shared,
            running: None,
        }
    }

    pub async fn run(mut self) -> Result<()> {
        tracing::info!(
            "Supervisor started; reconciling every {}s",
            self.reconcile_interval.as_secs()
        );
        loop {
            if let Err(err) = self.reconcile().await {
                tracing::error!("Reconcile failed: {err:?}");
            }
            sleep(self.reconcile_interval).await;
        }
    }

    async fn reconcile(&mut self) -> Result<()> {
        let lead = self.activation_lead.as_secs_f64();
        let cooldown = self.campaign_cooldown.as_secs_f64();

        // Bootstrap pending pools before computing the active set: a pool is only
        // "active" once it has a snapshot row, and that snapshot is what bootstrap
        // writes. Snapshotting at the current checkpoint is idempotent (ON CONFLICT
        // DO NOTHING), so an interrupted session keeps its existing snapshot.
        self.bootstrap(lead, cooldown).await;

        let active = self.db.active_pools(self.chain_id, lead, cooldown).await?;

        match (active.is_empty(), self.running.is_some()) {
            (true, true) => {
                tracing::info!("No active pools; stopping indexing session");
                if let Some(token) = self.running.take() {
                    token.cancel();
                }
                *self.shared.active.write().await = active;
            }
            (false, false) => {
                let floors = self.db.snapshot_floors(self.chain_id).await?;
                let start = active
                    .iter()
                    .filter_map(|pool| floors.get(pool))
                    .min()
                    .map(|floor| floor.max(&0).unsigned_abs() + 1);
                *self.shared.active.write().await = active.clone();
                *self.shared.floors.write().await = floors;

                tracing::info!(
                    "Starting fresh indexing session for {} active pool(s) from {start:?}",
                    active.len()
                );
                match self.start_cluster(start).await {
                    Ok(token) => self.running = Some(token),
                    Err(err) => tracing::error!("Could not start cluster: {err:?}"),
                }
            }
            (false, true) => {
                // Session already running; a pool may have just entered its window
                // and been bootstrapped above.
                let floors = self.db.snapshot_floors(self.chain_id).await?;
                *self.shared.active.write().await = active;
                *self.shared.floors.write().await = floors;
            }
            (true, false) => {
                // No active campaigns and the cluster is stopped — grace has already
                // elapsed (active_pools honors the cooldown). Clear the finished
                // session's state so the next campaign starts from a fresh snapshot
                // instead of resuming this watermark.
                if self.db.has_indexing_state(self.chain_id).await? {
                    tracing::info!("No active pools; clearing finished session state");
                    self.db
                        .reset_indexing_state(self.chain_id)
                        .await
                        .context("Could not reset finished session state")?;
                }
            }
        }

        Ok(())
    }

    async fn bootstrap(&self, lead: f64, cooldown: f64) {
        let pools = match self
            .db
            .pools_needing_bootstrap(self.chain_id, lead, cooldown)
            .await
        {
            Ok(pools) => pools,
            Err(err) => {
                tracing::error!("Could not load pools needing bootstrap: {err:?}");
                return;
            }
        };
        for pool in pools {
            match bootstrap_pool(
                &self.client,
                &self.chain_adapter,
                self.cetus_farms_package_id,
                pool,
            )
            .await
            {
                Ok(snapshot) => match self.db.save_pool_snapshot(self.chain_id, snapshot).await {
                    Ok(()) => tracing::info!("Bootstrapped pool {pool}"),
                    Err(err) => tracing::error!("Could not save snapshot for pool {pool}: {err:?}"),
                },
                Err(err) => tracing::error!("Could not bootstrap pool {pool}: {err:?}"),
            }
        }
    }

    async fn start_cluster(&self, start_checkpoint: Option<u64>) -> Result<CancellationToken> {
        let mut indexer = build_indexer(
            IndexerConfig {
                db: &self.db_config,
                remote_store_url: self.remote_store_url.as_deref(),
                rpc_api_url: Some(&self.rpc_api_url),
                start_checkpoint,
            },
            &MIGRATIONS,
        )
        .await?;

        indexer
            .sequential_pipeline(
                CetusHandler {
                    chain_id: self.chain_id,
                    cetus_package_id: self.cetus_package_id,
                    cetus_upgrade_package_ids: self.cetus_upgrade_package_ids.clone(),
                    shared: self.shared.clone(),
                },
                SequentialConfig::default(),
            )
            .await
            .context("Could not register cetus pipeline")?;

        let service = indexer.run().await.context("Could not run indexer")?;

        let token = CancellationToken::new();
        let stop = token.clone();
        tokio::spawn(async move {
            let _service = service;
            stop.cancelled().await;
            tracing::info!("Cetus indexer cluster stopped");
        });

        Ok(token)
    }
}
