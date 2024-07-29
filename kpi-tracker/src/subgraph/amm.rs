use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    types::{Address, BigDecimal, BigUint},
};

use super::{
    amm_subgraph_schema as schema, SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT,
};

// get pools query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    #[cynic(rename = "id")]
    pub address: Address,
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
}

#[derive(QueryVariables, Debug)]
pub struct PoolsVariables {
    page_size: i32,
    decimals_gt: Option<BigUint>,
    last_id: Option<Address>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "amm-subgraph",
    graphql_type = "Query",
    variables = "PoolsVariables"
)]
struct PoolsQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_id,
            token0_: { decimals_gt: $decimals_gt },
            token1_: { decimals_gt: $decimals_gt }
        }
    )]
    pools: Vec<SubgraphPool>,
}

pub struct Token {
    pub address: Address,
    pub decimals: BigUint,
    pub tvl: BigUint,
    pub price: BigDecimal,
}

pub struct Pool {
    pub address: Address,
    pub token0: Token,
    pub token1: Token,
}

pub struct AmmSubgraphClient {
    chain_id: BigUint,
    inner: SubgraphClient,
}

impl AmmSubgraphClient {
    pub fn new<U: reqwest::IntoUrl + 'static>(
        url: U,
        chain_id: BigUint,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            chain_id,
            inner: SubgraphClient::new(url, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)?,
        })
    }

    pub async fn fetch_pools(&self) -> Result<(BigUint, Vec<Pool>), SubgraphQueryError> {
        let mut last_id = Address::zero();

        let mut pools = vec![];
        loop {
            let paged_pools = self
                .inner
                .query(PoolsQuery::build(PoolsVariables {
                    page_size: SUBGRAPH_PAGE_SIZE,
                    decimals_gt: Some(BigUint::zero()),
                    last_id: Some(last_id),
                }))
                .await?
                .pools;

            last_id = if paged_pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::zero()
            } else {
                paged_pools.last().unwrap().address
            };

            pools.extend(paged_pools.into_iter().map(|pool| Pool {
                address: pool.address,
                token0: Token {
                    address: pool.token0.address,
                    decimals: pool.token0.decimals,
                    price: pool.token0_price,
                    tvl: pool.token0_tvl,
                },
                token1: Token {
                    address: pool.token1.address,
                    decimals: pool.token1.decimals,
                    price: pool.token1_price,
                    tvl: pool.token1_tvl,
                },
            }));

            if last_id.is_zero() {
                break;
            }
        }

        Ok((self.chain_id.clone(), pools))
    }
}
