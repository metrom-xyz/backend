use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use ethers::utils::hex::ToHexExt;
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    traits::ToPrimitive,
    types::{Address, BigUint},
};
use thiserror::Error;

use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_TIMEOUT},
    types::{self, Token},
};

use super::amm_subgraph_schema as schema;

// pool info query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: Address,
    pub symbol: String,
    pub name: String,
    pub decimals: BigUint,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Pool")]
struct PoolInfo {
    token0: SubgraphToken,
    token1: SubgraphToken,
}

#[derive(QueryVariables, Debug)]
struct PoolInfoVariables {
    pool: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "amm-subgraph",
    graphql_type = "Query",
    variables = "PoolInfoVariables"
)]
struct PoolInfoQuery {
    #[arguments(id: $pool)]
    pool: Option<PoolInfo>,
}

#[derive(Error, Debug)]
pub enum FetchPoolInfoError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("No pool with id {0} found")]
    NoPool(String),
    #[error("Could not convert decimals number {0} to u32")]
    ConvertDecimals(BigUint),
}

pub struct AmmSubgraphClient {
    amm: String,
    http: SubgraphClient,
}

impl AmmSubgraphClient {
    pub fn new<U: reqwest::IntoUrl>(amm: String, url: U) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            amm,
            http: SubgraphClient::new(url, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)?,
        })
    }

    pub async fn fetch_pool_info(
        &self,
        pool: Address,
    ) -> Result<Option<types::PoolInfo>, FetchPoolInfoError> {
        let encoded_pool = pool.encode_hex_with_prefix();
        let raw_info = self
            .http
            .query(PoolInfoQuery::build(PoolInfoVariables {
                pool: encoded_pool.clone().into(),
            }))
            .await
            .map_err(FetchPoolInfoError::Query)?
            .pool
            .ok_or(FetchPoolInfoError::NoPool(encoded_pool))?;

        let token0 = Token {
            address: raw_info.token0.id,
            symbol: raw_info.token0.symbol,
            name: raw_info.token0.name,
            decimals: raw_info.token0.decimals.clone().to_u32().ok_or(
                FetchPoolInfoError::ConvertDecimals(raw_info.token0.decimals),
            )?,
        };

        let token1 = Token {
            address: raw_info.token1.id,
            symbol: raw_info.token1.symbol,
            name: raw_info.token1.name,
            decimals: raw_info.token1.decimals.clone().to_u32().ok_or(
                FetchPoolInfoError::ConvertDecimals(raw_info.token1.decimals),
            )?,
        };

        Ok(Some(types::PoolInfo {
            address: pool,
            amm: self.amm.clone(),
            token0,
            token1,
        }))
    }
}
