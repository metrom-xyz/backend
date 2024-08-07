use std::{
    collections::{hash_map::Entry, HashMap},
    sync::Arc,
};

use futures::stream::{FuturesUnordered, StreamExt};
use metrom_commons::types::{BigUint, Pool as DbPool, Token as DbToken};
use thiserror::Error;

use crate::{
    db::{Db, WriteDbError},
    subgraph::{AmmSubgraphClient, FetchPoolsError, Pool},
};

#[derive(Error, Debug)]
pub enum UpdateTokensAndPoolsError {
    #[error("Could not fetch pools by chain")]
    FetchPools(#[source] FetchPoolsError),
    #[error("Could not update TVL measurements in the database")]
    Db(#[source] WriteDbError),
}

pub async fn update_tokens_and_pools(
    latest_valid_block_number: &BigUint,
    db: Db,
    amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
) -> Result<Vec<Pool>, UpdateTokensAndPoolsError> {
    tracing::info!("Updating tokens and pools");

    tracing::info!("Fetching pools by AMM at block {latest_valid_block_number}");
    let (pools_fetched, pools_by_amm) =
        fetch_pools_across_amms(&amm_subgraph_clients, latest_valid_block_number)
            .await
            .map_err(UpdateTokensAndPoolsError::FetchPools)?;
    tracing::info!(
        "{pools_fetched} pools fetched from AMM subgraphs at block {latest_valid_block_number}"
    );

    let mut tokens = HashMap::new();
    let mut pools = vec![];
    let mut out = vec![];
    for (amm, amm_pools) in pools_by_amm.into_iter() {
        for amm_pool in amm_pools.into_iter() {
            if let Entry::Vacant(entry) = tokens.entry(amm_pool.token0.address) {
                let mut symbol = amm_pool.token0.symbol.clone();
                symbol.truncate(64);

                let mut name = amm_pool.token0.name.clone();
                name.truncate(64);

                entry.insert(DbToken {
                    address: amm_pool.token0.address,
                    symbol,
                    name,
                    decimals: amm_pool.token0.decimals.clone(),
                });
            }

            if let Entry::Vacant(entry) = tokens.entry(amm_pool.token1.address) {
                let mut symbol = amm_pool.token1.symbol.clone();
                symbol.truncate(64);

                let mut name = amm_pool.token1.name.clone();
                name.truncate(64);

                entry.insert(DbToken {
                    address: amm_pool.token1.address,
                    symbol,
                    name,
                    decimals: amm_pool.token1.decimals.clone(),
                });
            }

            pools.push(DbPool {
                address: amm_pool.address,
                amm: amm.clone(),
                token0_address: amm_pool.token0.address,
                token1_address: amm_pool.token1.address,
                fee: amm_pool.fee.clone(),
            });

            out.push(amm_pool);
        }
    }

    db.update_tokens_and_pools(tokens.into_values().collect(), pools)
        .await
        .map_err(UpdateTokensAndPoolsError::Db)?;

    Ok(out)
}

async fn fetch_pools_across_amms(
    amm_subgraph_clients: &[AmmSubgraphClient],
    block: &BigUint,
) -> Result<(usize, HashMap<String, Vec<Pool>>), FetchPoolsError> {
    let mut futures = amm_subgraph_clients
        .iter()
        .map(|client| client.fetch_pools(block))
        .collect::<FuturesUnordered<_>>();

    let mut pools_fetched = 0;
    let mut pools_by_chain = HashMap::new();
    while let Some(res) = futures.next().await {
        let (amm, pools) = res?;
        pools_fetched += pools.len();
        pools_by_chain.insert(amm, pools);
    }

    Ok((pools_fetched, pools_by_chain))
}
