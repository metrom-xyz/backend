use std::sync::Arc;

use metrom_commons::{Address, BigUint, Pool};
use thiserror::Error;
use tokio::task::{JoinError, JoinSet};

use crate::subgraph::AmmSubgraphOps;

#[derive(Error, Debug)]
pub enum ResolveAmmSubgraphClientError {
    #[error("No subgraph client available for target chain with id {0}")]
    InvalidTargetChain(BigUint),
    #[error("No subgraph client available for resolved AMM {0}")]
    Invalid(String),
    #[error("No subgraph client available for pool 0x{0}")]
    Resolve(Address),
    #[error("Error while checking AMM ownership of pool {0}")]
    FetchOwnsPool(Address, #[source] JoinError),
}

#[tracing::instrument(skip_all)]
pub async fn resolve_amm_subgraph_client<A: AmmSubgraphOps>(
    pool: &Pool,
    amm_subgraph_clients: Arc<Vec<Arc<A>>>,
) -> Result<Arc<A>, ResolveAmmSubgraphClientError> {
    if let Some(amm) = &pool.amm {
        Ok(amm_subgraph_clients
            .iter()
            .find(|client| client.chain_id() == pool.chain_id && client.amm() == *amm)
            .ok_or(ResolveAmmSubgraphClientError::Invalid(amm.clone()))?
            .clone())
    } else {
        let mut join_set = JoinSet::new();
        for subgraph_client in amm_subgraph_clients.iter() {
            if subgraph_client.chain_id() != pool.chain_id {
                continue;
            }
            let subgraph_client = subgraph_client.clone();
            let pool_address = pool.address;
            join_set.spawn(async move {
                if let Ok(owned) = subgraph_client.fetch_owns_pool(&pool_address).await {
                    if owned {
                        Some(subgraph_client)
                    } else {
                        None
                    }
                } else {
                    None
                }
            });
        }

        while let Some(join_result) = join_set.join_next().await {
            let res = join_result
                .map_err(|err| ResolveAmmSubgraphClientError::FetchOwnsPool(pool.address, err))?;

            if let Some(res) = res {
                return Ok(res);
            }
        }

        Err(ResolveAmmSubgraphClientError::Resolve(pool.address))
    }
}
