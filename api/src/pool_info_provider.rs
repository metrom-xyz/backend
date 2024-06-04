use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use metrom_commons::types::Address;
use thiserror::Error;
use tokio::{
    sync::Mutex,
    task::{JoinError, JoinSet},
};

use crate::{cache::Cache, subgraph::AmmSubgraphClient, types::PoolInfo};

const POOL_INFO_CACHE_DURATION: Duration = Duration::from_secs(60 * 60 * 24);

#[derive(Error, Debug)]
pub enum GetPoolsInfoError {
    #[error("Error while resolving AMM for pool {0}")]
    FetchPoolInfo(Address, #[source] JoinError),
    #[error("Could not resolve AMM for pool {0}")]
    Resolve(Address),
}

#[derive(Clone)]
pub struct PoolInfoProvider {
    amm_subgraph_clients: Arc<Vec<Arc<AmmSubgraphClient>>>,
    cache: Arc<Mutex<Cache<Address, PoolInfo>>>,
}

impl PoolInfoProvider {
    pub fn new(amm_subgraph_clients: Vec<Arc<AmmSubgraphClient>>) -> Self {
        Self {
            amm_subgraph_clients: Arc::new(amm_subgraph_clients),
            cache: Arc::new(Mutex::new(Cache::new(POOL_INFO_CACHE_DURATION))),
        }
    }

    pub async fn fetch_unique_pools_info(
        &mut self,
        pools: HashSet<Address>,
    ) -> Result<HashMap<Address, PoolInfo>, GetPoolsInfoError> {
        let mut infos = HashMap::new();

        'outer: for pool in pools.into_iter() {
            let cache_guard = self.cache.lock().await;
            if let Some(pool_info) = cache_guard.get(&pool) {
                infos.insert(pool, pool_info);
            } else {
                // drop the mutex guard here so that the underlying value can be used
                // by other tasks while the network requests are being processed
                drop(cache_guard);

                let mut join_set = JoinSet::new();
                for subgraph_client in self.amm_subgraph_clients.iter() {
                    let subgraph_client = subgraph_client.clone();
                    let pool_address = pool;
                    join_set.spawn(async move {
                        if let Ok(Some(pool_info)) =
                            subgraph_client.fetch_pool_info(pool_address).await
                        {
                            Some(pool_info)
                        } else {
                            None
                        }
                    });
                }

                while let Some(join_result) = join_set.join_next().await {
                    let res =
                        join_result.map_err(|err| GetPoolsInfoError::FetchPoolInfo(pool, err))?;

                    if let Some(pool_info) = res {
                        self.cache.lock().await.set(pool, pool_info.clone());
                        infos.insert(pool, pool_info);
                        continue 'outer;
                    }
                }

                return Err(GetPoolsInfoError::Resolve(pool));
            }
        }

        Ok(infos)
    }
}
