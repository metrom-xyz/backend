use std::collections::HashMap;

use alloy::{
    hex::ToHexExt,
    primitives::{map::HashSet, ruint::FromUintError, Address},
};
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{amm_subgraph_schema as schema, SerdeAddress, SerdeF64, SerdeU256},
};
use thiserror::Error;

use crate::resolvers::pools::{PartiallyResolvedPool, Pool, PoolToken};

use super::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

// all pools query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: SerdeAddress,
    pub decimals: SerdeU256,
    pub symbol: String,
    pub name: String,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Pool")]
struct FullSubgraphPool {
    id: SerdeAddress,
    token0: SubgraphToken,
    token1: SubgraphToken,
    fee: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct AllPoolsQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "amm-subgraph",
    graphql_type = "Query",
    variables = "AllPoolsQueryVariables"
)]
struct AllPoolsQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id })]
    pools: Vec<FullSubgraphPool>,
}

// pools by addresses query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Token")]
pub struct WrappedTokenAddress {
    pub id: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Pool")]
struct SubgraphPool {
    id: SerdeAddress,
    token0: WrappedTokenAddress,
    token1: WrappedTokenAddress,
    fee: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PoolsByAddressQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
    addresses: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "amm-subgraph",
    graphql_type = "Query",
    variables = "PoolsByAddressQueryVariables"
)]
struct PoolsByAddressQuery {
    #[arguments(where: { id_in: $addresses })]
    pools: Vec<SubgraphPool>,
}

// priced pools by tokens query

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Pool")]
pub struct SubgraphPricedPool {
    pub id: SerdeAddress,
    pub token0: WrappedTokenAddress,
    pub token0_tvl: SerdeF64,
    pub token0_price: SerdeF64,
    pub token1: WrappedTokenAddress,
    pub token1_tvl: SerdeF64,
    pub token1_price: SerdeF64,
}

#[derive(QueryVariables, Debug)]
struct PricedPoolsByTokensQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
    base_token_addresses: Option<Vec<String>>,
    quote_token_addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "amm-subgraph",
    graphql_type = "Query",
    variables = "PricedPoolsByTokensQueryVariables"
)]
struct PricedPoolsByTokensQuery {
    #[arguments(
        first: $page_size,
        where: {
            and: [
                { id_gt: $last_id },
                {
                    or: [
                        {
                            and: [
                                { token0_in: $base_token_addresses },
                                { token1_in: $quote_token_addresses }
                            ]
                        },
                        {
                            and: [
                                { token0_in: $quote_token_addresses },
                                { token1_in: $base_token_addresses  }
                            ]
                        }
                    ]
                }
            ]
        }
    )]
    pools: Vec<SubgraphPricedPool>,
}

// priced pools by addresses query struct

#[derive(QueryVariables, Debug)]
struct PricedPoolsByAddressesQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
    addresses: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "amm-subgraph",
    graphql_type = "Query",
    variables = "PricedPoolsByAddressesQueryVariables"
)]
struct PricedPoolsByAddressesQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id, id_in: $addresses })]
    pools: Vec<SubgraphPricedPool>,
}

#[derive(Debug)]
pub struct PricedToken {
    pub address: Address,
    pub tvl: f64,
    pub price: f64,
}

#[derive(Debug)]
pub struct PricedPool {
    pub address: Address,
    pub token0: PricedToken,
    pub token1: PricedToken,
}

// all priced pools query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Pool")]
struct FullSubgraphPricedPool {
    id: SerdeAddress,
    token0: SubgraphToken,
    token0_tvl: SerdeF64,
    token1: SubgraphToken,
    token1_tvl: SerdeF64,
    fee: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct FullPricedPoolsContainingTokensQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
    addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "amm-subgraph",
    graphql_type = "Query",
    variables = "FullPricedPoolsContainingTokensQueryVariables"
)]
struct FullPricedPoolsContainingTokensQuery {
    #[arguments(
        first: $page_size,
        where: { 
            and: [
                { id_gt: $last_id },
                { or: [{ token0_in: $addresses }, { token1_in: $addresses }] }
            ]
        }
    )]
    pools: Vec<FullSubgraphPricedPool>,
}

#[derive(Debug)]
pub struct FullPricedToken {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub tvl: f64,
}

#[derive(Debug)]
pub struct FullPricedPool {
    pub address: Address,
    pub token0: FullPricedToken,
    pub token1: FullPricedToken,
    pub fee: Option<f64>,
}

#[derive(Error, Debug)]
pub enum FetchAllPoolsError {
    #[error("Could not fetch data from the subgraph")]
    Fetch(#[source] SubgraphQueryError),
    #[error("Could not convert decimals to i32")]
    ConvertDecimals(#[source] FromUintError<i32>),
    #[error("Could not convert fee to u32")]
    ConvertFee(#[source] FromUintError<u32>),
}

#[derive(Error, Debug)]
pub enum FetchPoolsByAddressError {
    #[error("Could not fetch data from the subgraph")]
    Fetch(#[source] SubgraphQueryError),
    #[error("Could not convert pool's fee to u32")]
    Convert(#[source] FromUintError<u32>),
}

#[derive(Error, Debug)]
pub enum FetchAllFullPricedPoolsError {
    #[error("Could not fetch data from the subgraph")]
    Fetch(#[source] SubgraphQueryError),
    #[error("Could not convert decimals to i32")]
    ConvertDecimals(#[source] FromUintError<i32>),
    #[error("Could not convert pool's fee to u32")]
    ConvertFee(#[source] FromUintError<u32>),
}

pub struct AmmSubgraphClient {
    pub amm: String,
    fee_unit: Option<f64>,
    client: SubgraphClient,
}

impl AmmSubgraphClient {
    pub fn new(
        amm: String,
        fee_unit: Option<f64>,
        endpoint: String,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            amm,
            fee_unit,
            client: SubgraphClient::new(endpoint, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)?,
        })
    }

    pub async fn fetch_all_pools(&self) -> Result<HashMap<Address, Pool>, FetchAllPoolsError> {
        let mut pools = HashMap::new();
        let mut last_id = Address::ZERO;

        loop {
            let subgraph_pools = self
                .client
                .query(AllPoolsQuery::build(AllPoolsQueryVariables {
                    page_size: Some(SUBGRAPH_PAGE_SIZE),
                    last_id: Some(SerdeAddress(last_id)),
                }))
                .await
                .map_err(FetchAllPoolsError::Fetch)?
                .pools;

            last_id = if subgraph_pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                subgraph_pools.last().unwrap().id.0
            };

            for pool in subgraph_pools.into_iter() {
                pools.insert(
                    pool.id.0,
                    Pool {
                        amm: self.amm.clone(),
                        token0: PoolToken {
                            address: pool.token0.id.0,
                            decimals: pool
                                .token0
                                .decimals
                                .0
                                .try_into()
                                .map_err(FetchAllPoolsError::ConvertDecimals)?,
                            name: pool.token0.name,
                            symbol: pool.token0.symbol,
                        },
                        token1: PoolToken {
                            address: pool.token1.id.0,
                            decimals: pool
                                .token1
                                .decimals
                                .0
                                .try_into()
                                .map_err(FetchAllPoolsError::ConvertDecimals)?,
                            name: pool.token1.name,
                            symbol: pool.token1.symbol,
                        },
                        fee: convert_subgraph_fee(pool.fee, self.fee_unit)
                            .map_err(FetchAllPoolsError::ConvertFee)?,
                    },
                );
            }

            if last_id.is_zero() {
                break;
            }
        }

        Ok(pools)
    }

    pub async fn fetch_pools_by_addresses(
        &self,
        addresses: Vec<Address>,
    ) -> Result<HashMap<Address, PartiallyResolvedPool>, FetchPoolsByAddressError> {
        let mut pools = HashMap::new();
        let mut last_id = Address::ZERO;

        let addresses: Vec<SerdeAddress> = addresses.into_iter().map(SerdeAddress).collect();
        loop {
            let subgraph_pools = self
                .client
                .query(PoolsByAddressQuery::build(PoolsByAddressQueryVariables {
                    page_size: Some(SUBGRAPH_PAGE_SIZE),
                    last_id: Some(SerdeAddress(last_id)),
                    addresses: Some(addresses.clone()),
                }))
                .await
                .map_err(FetchPoolsByAddressError::Fetch)?
                .pools;

            last_id = if subgraph_pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                subgraph_pools.last().unwrap().id.0
            };

            for pool in subgraph_pools.into_iter() {
                pools.insert(
                    pool.id.0,
                    PartiallyResolvedPool {
                        amm: self.amm.clone(),
                        token0_address: pool.token0.id.0,
                        token1_address: pool.token1.id.0,
                        fee: convert_subgraph_fee(pool.fee, self.fee_unit)
                            .map_err(FetchPoolsByAddressError::Convert)?,
                    },
                );
            }

            if last_id.is_zero() {
                break;
            }
        }

        Ok(pools)
    }

    pub async fn fetch_priced_pools_by_tokens(
        &self,
        base_token_addresses: Vec<Address>,
        quote_token_addresses: Vec<Address>,
    ) -> Result<Vec<PricedPool>, SubgraphQueryError> {
        let mut pools = vec![];
        let mut last_id = Address::ZERO;

        let base_token_addresses: Vec<String> = base_token_addresses
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();
        let quote_token_addresses: Vec<String> = quote_token_addresses
            .iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();
        loop {
            let subgraph_pools = self
                .client
                .query(PricedPoolsByTokensQuery::build(
                    PricedPoolsByTokensQueryVariables {
                        page_size: Some(SUBGRAPH_PAGE_SIZE),
                        last_id: Some(SerdeAddress(last_id)),
                        base_token_addresses: Some(base_token_addresses.clone()),
                        quote_token_addresses: Some(quote_token_addresses.clone()),
                    },
                ))
                .await?
                .pools;

            last_id = if subgraph_pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                subgraph_pools.last().unwrap().id.0
            };

            for pool in subgraph_pools.into_iter() {
                pools.push(convert_subgraph_priced_pool(pool));
            }

            if last_id.is_zero() {
                break;
            }
        }

        Ok(pools)
    }

    pub async fn fetch_priced_pools_by_addresses(
        &self,
        addresses: Vec<Address>,
    ) -> Result<Vec<PricedPool>, SubgraphQueryError> {
        let mut pools = vec![];
        let mut last_id = Address::ZERO;

        let addresses: Vec<SerdeAddress> = addresses.into_iter().map(SerdeAddress).collect();
        loop {
            let subgraph_pools = self
                .client
                .query(PricedPoolsByAddressesQuery::build(
                    PricedPoolsByAddressesQueryVariables {
                        page_size: Some(SUBGRAPH_PAGE_SIZE),
                        last_id: Some(SerdeAddress(last_id)),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await?
                .pools;

            last_id = if subgraph_pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                subgraph_pools.last().unwrap().id.0
            };

            for pool in subgraph_pools.into_iter() {
                pools.push(convert_subgraph_priced_pool(pool));
            }

            if last_id.is_zero() {
                break;
            }
        }

        Ok(pools)
    }

    pub async fn fetch_full_priced_pools_containing_tokens(
        &self,
        addresses: HashSet<Address>,
    ) -> Result<Vec<FullPricedPool>, FetchAllFullPricedPoolsError> {
        let mut full_priced_pools = vec![];
        let mut last_id = Address::ZERO;

        let addresses: Vec<String> = addresses.into_iter().map(|address| address.encode_hex_with_prefix() ).collect();
        loop {
            let pools = self
                .client
                .query(FullPricedPoolsContainingTokensQuery::build(
                    FullPricedPoolsContainingTokensQueryVariables {
                        page_size: Some(SUBGRAPH_PAGE_SIZE),
                        last_id: Some(SerdeAddress(last_id)),
                        addresses: Some(addresses.clone())
                    },
                ))
                .await
                .map_err(FetchAllFullPricedPoolsError::Fetch)?
                .pools;

            last_id = if pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                pools.last().unwrap().id.0
            };

            for pool in pools.into_iter() {
                full_priced_pools.push(FullPricedPool {
                    address: pool.id.0,
                    token0: FullPricedToken {
                        address: pool.token0.id.0,
                        decimals: pool
                            .token0
                            .decimals
                            .0
                            .try_into()
                            .map_err(FetchAllFullPricedPoolsError::ConvertDecimals)?,
                        symbol: pool.token0.symbol,
                        name: pool.token0.name,
                        tvl: pool.token0_tvl.0,
                    },
                    token1: FullPricedToken {
                        address: pool.token1.id.0,
                        decimals: pool
                            .token1
                            .decimals
                            .0
                            .try_into()
                            .map_err(FetchAllFullPricedPoolsError::ConvertDecimals)?,
                        symbol: pool.token1.symbol,
                        name: pool.token1.name,
                        tvl: pool.token1_tvl.0,
                    },
                    fee: convert_subgraph_fee(pool.fee, self.fee_unit)
                        .map_err(FetchAllFullPricedPoolsError::ConvertFee)?,
                })
            }

            if last_id.is_zero() {
                break;
            }
        }

        Ok(full_priced_pools)
    }
}

fn convert_subgraph_fee(
    fee: SerdeU256,
    fee_unit: Option<f64>,
) -> Result<Option<f64>, FromUintError<u32>> {
    Ok(if let Some(fee_unit) = fee_unit {
        let fee: u32 = fee.0.try_into()?;
        Some(fee as f64 / fee_unit * 100.0)
    } else {
        None
    })
}

fn convert_subgraph_priced_pool(subgraph_priced_pool: SubgraphPricedPool) -> PricedPool {
    PricedPool {
        address: subgraph_priced_pool.id.0,
        token0: PricedToken {
            address: subgraph_priced_pool.token0.id.0,
            tvl: subgraph_priced_pool.token0_tvl.0,
            price: subgraph_priced_pool.token0_price.0,
        },
        token1: PricedToken {
            address: subgraph_priced_pool.token1.id.0,
            tvl: subgraph_priced_pool.token1_tvl.0,
            price: subgraph_priced_pool.token1_price.0,
        },
    }
}
