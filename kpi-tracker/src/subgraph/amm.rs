use std::sync::LazyLock;

use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    traits::ToPrimitive,
    types::{Address, BigDecimal, BigUint},
};
use thiserror::Error;

use super::{
    amm_subgraph_schema as schema, SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT,
};

static BD_100: LazyLock<BigDecimal> = LazyLock::new(|| "100".parse::<BigDecimal>().unwrap());

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    #[cynic(rename = "id")]
    pub address: Address,
    pub symbol: String,
    pub name: String,
    pub decimals: BigUint,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Pool")]
pub struct SubgraphPool {
    #[cynic(rename = "id")]
    pub address: Address,
    pub token0: SubgraphToken,
    pub token1: SubgraphToken,
    pub token0_tvl: BigUint,
    pub token1_tvl: BigUint,
    pub token0_price: BigDecimal,
    pub token1_price: BigDecimal,
    pub fee: BigUint,
}

// get pools at block query structs

#[derive(QueryVariables, Debug)]
pub struct PoolsAtBlockVariables {
    page_size: i32,
    block: i32,
    last_id: Option<Address>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "amm-subgraph",
    graphql_type = "Query",
    variables = "PoolsAtBlockVariables"
)]
struct PoolsAtBlockQuery {
    #[arguments(
        first: $page_size,
        block: { number: $block },
        where: { id_gt: $last_id }
    )]
    pools: Vec<SubgraphPool>,
}

pub struct Token {
    pub address: Address,
    pub symbol: String,
    pub name: String,
    pub decimals: BigUint,
    pub tvl: BigUint,
    pub price: BigDecimal,
}

pub struct Pool {
    pub address: Address,
    pub token0: Token,
    pub token1: Token,
    pub fee: BigDecimal,
}

#[derive(Error, Debug)]
pub enum FetchPoolsError {
    #[error("Cannot convert given block value {0} to i32")]
    ConvertBlock(BigUint),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
}

pub struct AmmSubgraphClient {
    amm: String,
    fee_unit: BigDecimal,
    inner: SubgraphClient,
}

impl AmmSubgraphClient {
    pub fn new<U: reqwest::IntoUrl + 'static>(
        amm: String,
        url: U,
        fee_unit: BigUint,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            amm,
            fee_unit: fee_unit.into(),
            inner: SubgraphClient::new(url, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)?,
        })
    }

    pub async fn fetch_pools(
        &self,
        block: &BigUint,
    ) -> Result<(String, Vec<Pool>), FetchPoolsError> {
        let mut last_id = Address::zero();

        let mut pools = vec![];
        loop {
            let block = block
                .clone()
                .to_i32()
                .ok_or(FetchPoolsError::ConvertBlock(block.clone()))?;
            let paged_pools = self
                .inner
                .query(PoolsAtBlockQuery::build(PoolsAtBlockVariables {
                    page_size: SUBGRAPH_PAGE_SIZE,
                    block,
                    last_id: Some(last_id),
                }))
                .await
                .map_err(FetchPoolsError::Query)?
                .pools;

            last_id = if paged_pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::zero()
            } else {
                paged_pools.last().unwrap().address
            };

            pools.extend(paged_pools.into_iter().map(|pool| {
                let pool_fee: BigDecimal = pool.fee.into();
                let pool_fee = pool_fee / self.fee_unit.clone() * BD_100.clone();

                Pool {
                    address: pool.address,
                    token0: Token {
                        address: pool.token0.address,
                        symbol: pool.token0.symbol,
                        name: pool.token0.name,
                        decimals: pool.token0.decimals,
                        price: pool.token0_price,
                        tvl: pool.token0_tvl,
                    },
                    token1: Token {
                        address: pool.token1.address,
                        symbol: pool.token1.symbol,
                        name: pool.token1.name,
                        decimals: pool.token1.decimals,
                        price: pool.token1_price,
                        tvl: pool.token1_tvl,
                    },
                    fee: pool_fee,
                }
            }));

            if last_id.is_zero() {
                break;
            }
        }

        Ok((self.amm.clone(), pools))
    }
}
