use std::{
    collections::{hash_map::Entry, HashMap},
    sync::Arc,
};

use futures::stream::{FuturesUnordered, StreamExt};
use metrom_commons::types::{BigUint, LightBlock, Pool, Token};
use thiserror::Error;

use crate::{
    commons::{BaseTokens, SubgraphFetchedPool},
    db::{Db, WriteDbError},
    subgraph::{AmmSubgraphClient, FetchPoolsError},
};

#[derive(Error, Debug)]
pub enum UpdateTokensAndPoolsError {
    #[error("Could not fetch pools by chain")]
    FetchPoolsAcrossAmms(#[source] FetchPoolsAcrossAmmsError),
    #[error("Could not update TVL measurements in the database")]
    Db(#[source] WriteDbError),
}

pub async fn update_tokens_and_pools(
    chain_id: BigUint,
    block: LightBlock,
    db: Db,
    amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
    base_tokens: Arc<BaseTokens>,
) -> Result<Vec<SubgraphFetchedPool>, UpdateTokensAndPoolsError> {
    tracing::info!("Updating tokens and pools");

    tracing::info!("Fetching pools by AMM");
    let (pools_fetched, pools_by_amm) =
        fetch_pools_across_amms(&block, &amm_subgraph_clients, base_tokens.clone())
            .await
            .map_err(UpdateTokensAndPoolsError::FetchPoolsAcrossAmms)?;
    tracing::info!(
        "{} pools fetched from AMM subgraphs at block {}",
        pools_fetched,
        block.number
    );

    let mut tokens = HashMap::new();
    let mut pools = vec![];

    // always make sure base tokens are in the database, even if no pair with them is present
    for (_, base_token) in base_tokens.iter() {
        tokens.insert(
            base_token.address,
            Token {
                chain_id: chain_id.clone(),
                address: base_token.address,
                symbol: base_token.symbol.clone(),
                name: base_token.name.clone(),
                decimals: base_token.decimals.clone(),
            },
        );
    }

    let mut out = vec![];
    for (amm, amm_pools) in pools_by_amm.into_iter() {
        for amm_pool in amm_pools.into_iter() {
            if let Entry::Vacant(entry) = tokens.entry(amm_pool.token0.address) {
                let mut symbol = amm_pool.token0.symbol.clone();
                symbol.truncate(64);

                let mut name = amm_pool.token0.name.clone();
                name.truncate(64);

                entry.insert(Token {
                    chain_id: chain_id.clone(),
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

                entry.insert(Token {
                    chain_id: chain_id.clone(),
                    address: amm_pool.token1.address,
                    symbol,
                    name,
                    decimals: amm_pool.token1.decimals.clone(),
                });
            }

            pools.push(Pool {
                chain_id: chain_id.clone(),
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

#[derive(Error, Debug)]
pub enum FetchPoolsAcrossAmmsError {
    #[error("Could not fetch pools")]
    FetchPools(#[source] FetchPoolsError),
}

async fn fetch_pools_across_amms(
    block: &LightBlock,
    amm_subgraph_clients: &[AmmSubgraphClient],
    base_tokens: Arc<BaseTokens>,
) -> Result<(usize, HashMap<String, Vec<SubgraphFetchedPool>>), FetchPoolsAcrossAmmsError> {
    let block_number = block.number.clone();
    let mut futures = amm_subgraph_clients
        .iter()
        .map(|client| {
            client.fetch_pools(
                &block_number,
                base_tokens
                    .values()
                    .map(|base_token| &base_token.address)
                    .collect(),
            )
        })
        .collect::<FuturesUnordered<_>>();

    let mut pools_fetched = 0;
    let mut pools_by_chain = HashMap::new();
    while let Some(res) = futures.next().await {
        let (amm, pools) = res.map_err(FetchPoolsAcrossAmmsError::FetchPools)?;
        pools_fetched += pools.len();
        pools_by_chain.insert(amm, pools);
    }

    Ok((pools_fetched, pools_by_chain))
}
