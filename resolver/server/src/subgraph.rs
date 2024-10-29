use std::{collections::HashMap, num::ParseFloatError, time::Duration};

use alloy::{
    hex::ToHexExt,
    primitives::{
        ruint::FromUintError,
        utils::{format_units, UnitsError},
        Address, U256,
    },
};
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{pools_amm_subgraph_schema as schema, SerdeAddress, SerdeU256},
    types::amm::Amm,
};
use metrom_resolver_commons::{Pool, PoolToken};
use thiserror::Error;

const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
const SUBGRAPH_MAX_RPS: u32 = 3;
const SUBGRAPH_PAGE_SIZE: i32 = 1000;

#[derive(Debug)]
pub struct PartiallyResolvedPool {
    pub dex: String,
    pub amm: Amm,
    pub token_addresses: Vec<Address>,
    pub fee: Option<f64>,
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
    pub dex: String,
    pub amm: Amm,
    pub address: Address,
    pub tokens: Vec<FullPricedToken>,
    pub fee: Option<f64>,
}

#[derive(Debug)]
pub struct PricedToken {
    pub address: Address,
    pub tvl: f64,
}

#[derive(Debug)]
pub struct PricedPool {
    pub address: Address,
    pub tokens: Vec<PricedToken>,
}

#[derive(Error, Debug)]
pub enum AmmSubgraphClientError {
    #[error("Could not instantiate subgraph client")]
    New(#[source] SubgraphClientError),
    #[error("Could not fetch data from the subgraph")]
    Fetch(#[source] SubgraphQueryError),
    #[error("Could not convert decimals to i32")]
    ConvertDecimals(#[source] FromUintError<i32>),
    #[error("Could not convert fee to u32")]
    ConvertFee(#[source] FromUintError<u32>),
    #[error("Could not convert TVL")]
    ConvertTvl(#[source] ConvertTvlError),
    #[error("Could not convert subgraph priced pool")]
    ConvertPricedPool(#[source] ConvertSubgraphPricedPoolError),
}

// shared query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "pools-amm-subgraph", graphql_type = "Token")]
pub struct SubgraphTokenData {
    pub id: SerdeAddress,
    pub decimals: SerdeU256,
    pub symbol: String,
    pub name: String,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "pools-amm-subgraph", graphql_type = "PoolToken")]
pub struct FullSubgraphToken {
    pub data: SubgraphTokenData,
    pub tvl: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "pools-amm-subgraph", graphql_type = "Pool")]
struct FullSubgraphPool {
    id: SerdeAddress,
    tokens: Vec<FullSubgraphToken>,
    fee: SerdeU256,
}

// all pools query struct

#[derive(QueryVariables, Debug)]
struct AllPoolsQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "pools-amm-subgraph",
    graphql_type = "Query",
    variables = "AllPoolsQueryVariables"
)]
struct AllPoolsQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id })]
    pools: Vec<FullSubgraphPool>,
}

// pools by addresses query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "pools-amm-subgraph", graphql_type = "Token")]
pub struct WrappedTokenAddress {
    pub id: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "pools-amm-subgraph", graphql_type = "PoolToken")]
pub struct WrappedPoolTokenData {
    pub data: WrappedTokenAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "pools-amm-subgraph", graphql_type = "Pool")]
struct SubgraphPool {
    id: SerdeAddress,
    tokens: Vec<WrappedPoolTokenData>,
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
    schema = "pools-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolsByAddressQueryVariables"
)]
struct PoolsByAddressQuery {
    #[arguments(where: { id_in: $addresses })]
    pools: Vec<SubgraphPool>,
}

// priced pools by tokens query

#[derive(QueryFragment, Debug)]
#[cynic(schema = "pools-amm-subgraph", graphql_type = "Token")]
pub struct SubgraphPricedPoolTokenData {
    pub id: SerdeAddress,
    pub decimals: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "pools-amm-subgraph", graphql_type = "PoolToken")]
pub struct SubgraphPricedPoolToken {
    pub data: SubgraphPricedPoolTokenData,
    pub tvl: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "pools-amm-subgraph", graphql_type = "Pool")]
pub struct SubgraphPricedPool {
    pub id: SerdeAddress,
    pub tokens: Vec<SubgraphPricedPoolToken>,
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
    schema = "pools-amm-subgraph",
    graphql_type = "Query",
    variables = "PricedPoolsByTokensQueryVariables"
)]
struct PricedPoolsByTokensQuery {
    #[arguments(
        first: $page_size,
        where: {
            and: [
                { id_gt: $last_id },
                { tokens_: { data_in: $base_token_addresses } },
                { tokens_: { data_in: $quote_token_addresses } }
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
    schema = "pools-amm-subgraph",
    graphql_type = "Query",
    variables = "PricedPoolsByAddressesQueryVariables"
)]
struct PricedPoolsByAddressesQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id, id_in: $addresses })]
    pools: Vec<SubgraphPricedPool>,
}

// all priced pools query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "pools-amm-subgraph", graphql_type = "Pool")]
struct FullSubgraphPricedPool {
    id: SerdeAddress,
    tokens: Vec<FullSubgraphToken>,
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
    schema = "pools-amm-subgraph",
    graphql_type = "Query",
    variables = "FullPricedPoolsContainingTokensQueryVariables"
)]
struct FullPricedPoolsContainingTokensQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_id, tokens_: { data_in: $addresses } }
    )]
    pools: Vec<FullSubgraphPricedPool>,
}

pub struct AmmSubgraphClient {
    pub dex: String,
    pub amm: Amm,
    fee_unit: Option<f64>,
    client: SubgraphClient,
}

impl AmmSubgraphClient {
    pub fn new(
        dex: String,
        amm: Amm,
        fee_unit: Option<f64>,
        endpoint: String,
    ) -> Result<Self, AmmSubgraphClientError> {
        Ok(Self {
            dex,
            amm,
            fee_unit,
            client: SubgraphClient::new(endpoint, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)
                .map_err(AmmSubgraphClientError::New)?,
        })
    }

    pub async fn fetch_all_pools(&self) -> Result<HashMap<Address, Pool>, AmmSubgraphClientError> {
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
                .map_err(AmmSubgraphClientError::Fetch)?
                .pools;

            last_id = if subgraph_pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                subgraph_pools.last().unwrap().id.0
            };

            for pool in subgraph_pools.into_iter() {
                let mut tokens = vec![];
                for token in pool.tokens.into_iter() {
                    tokens.push(PoolToken {
                        address: token.data.id.0,
                        decimals: token
                            .data
                            .decimals
                            .0
                            .try_into()
                            .map_err(AmmSubgraphClientError::ConvertDecimals)?,
                        name: token.data.name,
                        symbol: token.data.symbol,
                    });
                }

                pools.insert(
                    pool.id.0,
                    Pool {
                        dex: self.dex.clone(),
                        amm: self.amm,
                        tokens,
                        fee: convert_subgraph_fee(pool.fee, self.fee_unit)
                            .map_err(AmmSubgraphClientError::ConvertFee)?,
                    },
                );
            }

            if last_id.is_zero() {
                break;
            }
        }

        Ok(pools)
    }

    pub async fn fetch_partially_resolved_pools_by_addresses(
        &self,
        addresses: Vec<Address>,
    ) -> Result<HashMap<Address, PartiallyResolvedPool>, AmmSubgraphClientError> {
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
                .map_err(AmmSubgraphClientError::Fetch)?
                .pools;

            last_id = if subgraph_pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                subgraph_pools.last().unwrap().id.0
            };

            for pool in subgraph_pools.into_iter() {
                let mut token_addresses: Vec<Address> = pool
                    .tokens
                    .into_iter()
                    .map(|token| token.data.id.0)
                    .collect();
                token_addresses.sort();

                pools.insert(
                    pool.id.0,
                    PartiallyResolvedPool {
                        dex: self.dex.clone(),
                        amm: self.amm,
                        token_addresses,
                        fee: convert_subgraph_fee(pool.fee, self.fee_unit)
                            .map_err(AmmSubgraphClientError::ConvertFee)?,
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
    ) -> Result<Vec<PricedPool>, AmmSubgraphClientError> {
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
                .await
                .map_err(AmmSubgraphClientError::Fetch)?
                .pools;

            last_id = if subgraph_pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                subgraph_pools.last().unwrap().id.0
            };

            for pool in subgraph_pools.into_iter() {
                pools.push(
                    convert_subgraph_priced_pool(pool)
                        .map_err(AmmSubgraphClientError::ConvertPricedPool)?,
                );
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
    ) -> Result<Vec<PricedPool>, AmmSubgraphClientError> {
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
                .await
                .map_err(AmmSubgraphClientError::Fetch)?
                .pools;

            last_id = if subgraph_pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                subgraph_pools.last().unwrap().id.0
            };

            for pool in subgraph_pools.into_iter() {
                pools.push(
                    convert_subgraph_priced_pool(pool)
                        .map_err(AmmSubgraphClientError::ConvertPricedPool)?,
                );
            }

            if last_id.is_zero() {
                break;
            }
        }

        Ok(pools)
    }

    pub async fn fetch_full_priced_pools_containing_tokens(
        &self,
        addresses: Vec<Address>,
    ) -> Result<Vec<FullPricedPool>, AmmSubgraphClientError> {
        let mut full_priced_pools = vec![];
        let mut last_id = Address::ZERO;

        let addresses: Vec<String> = addresses
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();
        loop {
            let pools = self
                .client
                .query(FullPricedPoolsContainingTokensQuery::build(
                    FullPricedPoolsContainingTokensQueryVariables {
                        page_size: Some(SUBGRAPH_PAGE_SIZE),
                        last_id: Some(SerdeAddress(last_id)),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await
                .map_err(AmmSubgraphClientError::Fetch)?
                .pools;

            last_id = if pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                pools.last().unwrap().id.0
            };

            for pool in pools.into_iter() {
                let mut tokens = vec![];
                for token in pool.tokens.into_iter() {
                    let decimals = token
                        .data
                        .decimals
                        .0
                        .try_into()
                        .map_err(AmmSubgraphClientError::ConvertDecimals)?;

                    tokens.push(FullPricedToken {
                        address: token.data.id.0,
                        decimals,
                        name: token.data.name,
                        symbol: token.data.symbol,
                        tvl: convert_tvl(decimals, token.tvl.0)
                            .map_err(AmmSubgraphClientError::ConvertTvl)?,
                    });
                }
                tokens.sort_by_key(|token| token.address);

                full_priced_pools.push(FullPricedPool {
                    dex: self.dex.clone(),
                    amm: self.amm,
                    address: pool.id.0,
                    tokens,
                    fee: convert_subgraph_fee(pool.fee, self.fee_unit)
                        .map_err(AmmSubgraphClientError::ConvertFee)?,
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

#[derive(Error, Debug)]
pub enum ConvertSubgraphPricedPoolError {
    #[error("Could not convert decimals")]
    Decimals(#[source] FromUintError<i32>),
    #[error("Could not convert TVL")]
    Tvl(#[source] ConvertTvlError),
}

fn convert_subgraph_priced_pool(
    subgraph_priced_pool: SubgraphPricedPool,
) -> Result<PricedPool, ConvertSubgraphPricedPoolError> {
    let mut tokens = vec![];
    for token in subgraph_priced_pool.tokens.into_iter() {
        let decimals = token
            .data
            .decimals
            .0
            .try_into()
            .map_err(ConvertSubgraphPricedPoolError::Decimals)?;

        tokens.push(PricedToken {
            address: token.data.id.0,
            tvl: convert_tvl(decimals, token.tvl.0).map_err(ConvertSubgraphPricedPoolError::Tvl)?,
        });
    }
    tokens.sort_by_key(|token| token.address);

    Ok(PricedPool {
        address: subgraph_priced_pool.id.0,
        tokens,
    })
}

#[derive(Error, Debug)]
pub enum ConvertTvlError {
    #[error("Could not format TVL")]
    Format(#[source] UnitsError),
    #[error("Could not parse TVL")]
    Parse(#[source] ParseFloatError),
}

fn convert_tvl(decimals: i32, tvl: U256) -> Result<f64, ConvertTvlError> {
    let tvl = format_units(tvl, decimals as u8).map_err(ConvertTvlError::Format)?;
    let tvl: f64 = tvl.parse().map_err(ConvertTvlError::Parse)?;
    Ok(tvl)
}
