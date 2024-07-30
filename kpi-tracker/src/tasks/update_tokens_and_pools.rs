use std::{collections::HashMap, sync::Arc};

use chrono::NaiveDateTime;
use metrom_commons::{
    clients::subgraph::SubgraphQueryError,
    types::{Pool as DbPool, Token as DbToken},
};
use thiserror::Error;

use crate::{
    db::{Db, WriteDbError},
    subgraph::AmmSubgraphClient,
    utils::fetch_pools_across_amms,
};

pub struct UpdateTokensAndPoolsParams {
    pub db: Db,
    pub amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
}

#[derive(Error, Debug)]
pub enum UpdateTokensAndPoolsError {
    #[error("Could not fetch pools by chain")]
    FetchPools(#[source] SubgraphQueryError),
    #[error("Could not update TVL measurements in the database")]
    Db(#[source] WriteDbError),
}

// TODO: use a checkpointing mechanism to avoid refetching and re-storing in the database the pools
// every single time
pub async fn update_tokens_and_pools(
    _execution_time: NaiveDateTime,
    params: Arc<UpdateTokensAndPoolsParams>,
) -> Result<(), UpdateTokensAndPoolsError> {
    tracing::info!("Updating tokens and pools");

    tracing::info!("Fetching pools by AMM");
    let (pools_fetched, pools_by_amm) = fetch_pools_across_amms(&params.amm_subgraph_clients)
        .await
        .map_err(UpdateTokensAndPoolsError::FetchPools)?;
    tracing::info!("{pools_fetched} pools fetched from AMM subgraphs");

    let mut tokens = HashMap::new();
    let mut pools = vec![];
    for (amm, amm_pools) in pools_by_amm.into_iter() {
        for amm_pool in amm_pools.into_iter() {
            if !tokens.contains_key(&amm_pool.token0.address) {
                let mut symbol = amm_pool.token0.symbol;
                symbol.truncate(64);

                let mut name = amm_pool.token0.name;
                name.truncate(64);

                tokens.insert(
                    amm_pool.token0.address,
                    DbToken {
                        address: amm_pool.token0.address,
                        symbol,
                        name,
                        decimals: amm_pool.token0.decimals,
                    },
                );
            }

            if !tokens.contains_key(&amm_pool.token1.address) {
                let mut symbol = amm_pool.token1.symbol;
                symbol.truncate(64);

                let mut name = amm_pool.token1.name;
                name.truncate(64);

                tokens.insert(
                    amm_pool.token1.address,
                    DbToken {
                        address: amm_pool.token1.address,
                        symbol,
                        name,
                        decimals: amm_pool.token1.decimals,
                    },
                );
            }

            pools.push(DbPool {
                amm: amm.clone(),
                address: amm_pool.address,
                token0_address: amm_pool.token0.address,
                token1_address: amm_pool.token1.address,
            });
        }
    }

    params
        .db
        .update_tokens_and_pools(tokens.into_values().collect(), pools)
        .await
        .map_err(UpdateTokensAndPoolsError::Db)?;

    Ok(())
}
