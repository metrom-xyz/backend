use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::Address;
use futures::{stream::FuturesUnordered, StreamExt};
use metrom_commons::clients::GetRetryableRpcHttpClientError;
use serde::Serialize;
use thiserror::Error;

use crate::{
    db::{Db, ReadDbError},
    subgraphs::amm::{AmmSubgraphClient, FetchPoolsByAddressError},
};

use super::tokens::{ResolveTokensError, TokensResolver};

pub struct PartiallyResolvedPool {
    pub amm: String,
    pub token0_address: Address,
    pub token1_address: Address,
    pub fee: Option<f64>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PoolToken {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Pool {
    pub amm: String,
    pub token0: PoolToken,
    pub token1: PoolToken,
    pub fee: Option<f64>,
}

#[derive(Error, Debug)]
pub enum ResolvePoolsError {
    #[error("Could not fetch pools from the database")]
    Db(#[source] ReadDbError),
    #[error("Could not fetch pools from subgraph on chain with id {0}")]
    Subgraph(i32, #[source] FetchPoolsByAddressError),
    #[error("Could not resolve pool tokens")]
    ResolveTokens(#[source] ResolveTokensError),
    #[error("Could not find resolved token 0 with address {0}")]
    MissingToken0(Address),
    #[error("Could not find resolved token 1 with address {0}")]
    MissingToken1(Address),
}

pub struct PoolsResolver {
    chain_id: i32,
    db: Arc<Db>,
    amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
}

impl PoolsResolver {
    pub fn new(
        chain_id: i32,
        db: Arc<Db>,
        amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
    ) -> Result<Self, GetRetryableRpcHttpClientError> {
        Ok(Self {
            chain_id,
            db,
            amm_subgraph_clients,
        })
    }

    pub async fn resolve(
        &self,
        addresses: HashSet<Address>,
        tokens_resolver: &TokensResolver,
    ) -> Result<(i32, HashMap<Address, Pool>), ResolvePoolsError> {
        if addresses.is_empty() {
            return Ok((self.chain_id, HashMap::new()));
        }

        let mut resolved = self
            .db
            .read_pools(self.chain_id, &addresses)
            .await
            .map_err(ResolvePoolsError::Db)?;

        let unresolved_addresses: Vec<Address> = addresses
            .into_iter()
            .filter(|address| !resolved.contains_key(address))
            .collect();

        if unresolved_addresses.is_empty() {
            return Ok((self.chain_id, resolved));
        }

        let mut futures: FuturesUnordered<_> = self
            .amm_subgraph_clients
            .iter()
            .map(|client| client.fetch_pools_by_addresses(unresolved_addresses.clone()))
            .collect();

        let mut partially_resolved_pools = HashMap::new();
        while let Some(result) = futures.next().await {
            partially_resolved_pools.extend(
                result
                    .map_err(|err| ResolvePoolsError::Subgraph(self.chain_id, err))?
                    .into_iter(),
            );
        }

        let (_, resolved_tokens) = tokens_resolver
            .resolve(
                partially_resolved_pools
                    .iter()
                    .fold(HashSet::new(), |mut acc, (_, pool)| {
                        acc.insert(pool.token0_address);
                        acc.insert(pool.token1_address);
                        acc
                    }),
            )
            .await
            .map_err(ResolvePoolsError::ResolveTokens)?;

        let mut to_cache = HashMap::new();
        for (address, pool) in partially_resolved_pools.into_iter() {
            let resolved_token0 = resolved_tokens
                .get(&pool.token0_address)
                .ok_or(ResolvePoolsError::MissingToken0(pool.token0_address))?
                .clone();
            let resolved_token1 = resolved_tokens
                .get(&pool.token1_address)
                .ok_or(ResolvePoolsError::MissingToken1(pool.token1_address))?
                .clone();

            let pool = Pool {
                amm: pool.amm,
                token0: PoolToken {
                    address: pool.token0_address,
                    decimals: resolved_token0.decimals,
                    symbol: resolved_token0.symbol,
                    name: resolved_token0.name,
                },
                token1: PoolToken {
                    address: pool.token1_address,
                    decimals: resolved_token1.decimals,
                    symbol: resolved_token1.symbol,
                    name: resolved_token1.name,
                },
                fee: pool.fee,
            };

            resolved.insert(address, pool.clone());
            to_cache.insert(address, pool);
        }

        if let Err(err) = self.db.write_pools(self.chain_id, to_cache).await {
            tracing::error!(
                "An error occurred while writing the resolved pools to the database: {:?}",
                err
            )
        }

        Ok((self.chain_id, resolved))
    }
}
