use std::collections::HashMap;

use alloy::{
    hex::ToHexExt,
    primitives::{ruint::FromUintError, Address, U256},
};
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{
        concentrated_liquidity_amm_subgraph_schema as schema, SerdeAddress, SerdeF64, SerdeU256,
    },
    types::amm::Amm,
};
use thiserror::Error;

use super::{
    convert_tvl, AmmSubgraphClient, ConcentratedFullPriceableAmmPool, ConcentratedPriceableAmmPool,
    ConvertTvlError, FullPriceableAmmPool, FullTokenWithTvl, PartiallyResolvedAmmPool,
    PriceableAmmPool, TokenWithTvl, SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT,
};

#[derive(Error, Debug)]
pub enum ConcentratedAmmSubgraphClientError {
    #[error("Could not fetch data from the subgraph")]
    Fetch(#[source] SubgraphQueryError),
    #[error("Could not convert fee to u32")]
    ConvertFee(#[source] FromUintError<u32>),
    #[error("Could not convert subgraph priceable pool")]
    ConvertPriceableAmmPool(#[source] ConvertSubgraphPriceableAmmPoolError),
    #[error("Could not convert subgraph priceable pool")]
    ConvertFullPriceableAmmPool(#[source] ConvertFullSubgraphPriceableAmmPoolError),
    #[error("This AMM does not support fetching all pools with TVL")]
    Unsupported,
}

// shared query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Token")]
pub struct FullSubgraphToken {
    pub id: SerdeAddress,
    pub decimals: SerdeU256,
    pub symbol: String,
    pub name: String,
}

// pools by addresses query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Token")]
pub struct WrappedTokenAddress {
    pub id: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Pool")]
struct SubgraphAmmPool {
    id: SerdeAddress,
    token0: WrappedTokenAddress,
    token1: WrappedTokenAddress,
    fee: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct AmmPoolsByAddressQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
    addresses: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "Query",
    variables = "AmmPoolsByAddressQueryVariables"
)]
struct AmmPoolsByAddressQuery {
    #[arguments(where: { id_in: $addresses })]
    pools: Vec<SubgraphAmmPool>,
}

// priceable pools by tokens query

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Token")]
pub struct SubgraphPriceableAmmPoolToken {
    pub id: SerdeAddress,
    pub decimals: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Pool")]
pub struct SubgraphPriceableAmmPool {
    pub id: SerdeAddress,
    pub token0: SubgraphPriceableAmmPoolToken,
    pub token1: SubgraphPriceableAmmPoolToken,
    pub token0_tvl: SerdeU256,
    pub token1_tvl: SerdeU256,
    pub price: SerdeF64,
}

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsByTokensQueryVariables {
    page_size: Option<i32>,
    last_token0_pools_id: Option<SerdeAddress>,
    last_token1_pools_id: Option<SerdeAddress>,
    liquidity_gt: Option<SerdeU256>,
    base_token_addresses: Option<Vec<String>>,
    quote_token_addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "Query",
    variables = "PriceableAmmPoolsByTokensQueryVariables"
)]
struct PriceableAmmPoolsByTokensQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_token0_pools_id,
            liquidity_gt: $liquidity_gt,
            token0_in: $base_token_addresses,
            token1_in: $quote_token_addresses
        }
    )]
    #[cynic(rename = "pools")]
    token0_pools: Vec<SubgraphPriceableAmmPool>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_token0_pools_id,
            liquidity_gt: $liquidity_gt,
            token0_in: $quote_token_addresses,
            token1_in: $base_token_addresses
        }
    )]
    #[cynic(rename = "pools")]
    token1_pools: Vec<SubgraphPriceableAmmPool>,
}

// priceable pools by addresses query struct

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsByAddressesQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
    liquidity_gt: Option<SerdeU256>,
    addresses: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "Query",
    variables = "PriceableAmmPoolsByAddressesQueryVariables"
)]
struct PriceableAmmPoolsByAddressesQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_id,
            id_in: $addresses,
            liquidity_gt: $liquidity_gt
        }
    )]
    pools: Vec<SubgraphPriceableAmmPool>,
}

// all priceable pools query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Pool")]
struct FullSubgraphPriceableAmmPool {
    id: SerdeAddress,
    token0: FullSubgraphToken,
    token1: FullSubgraphToken,
    token0_tvl: SerdeU256,
    token1_tvl: SerdeU256,
    price: SerdeF64,
    fee: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct FullPriceableAmmPoolsContainingTokensQueryVariables {
    page_size: Option<i32>,
    last_token0_pool_id: Option<SerdeAddress>,
    last_token1_pool_id: Option<SerdeAddress>,
    liquidity_gt: Option<SerdeU256>,
    addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "Query",
    variables = "FullPriceableAmmPoolsContainingTokensQueryVariables"
)]
struct FullPriceableAmmPoolsContainingTokensQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_token0_pool_id, liquidity_gt: $liquidity_gt, token0_in: $addresses }
    )]
    #[cynic(rename = "pools")]
    token0_pools: Vec<FullSubgraphPriceableAmmPool>,
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_token1_pool_id, liquidity_gt: $liquidity_gt, token1_in: $addresses }
    )]
    #[cynic(rename = "pools")]
    token1_pools: Vec<FullSubgraphPriceableAmmPool>,
}

pub struct ConcentratedAmmSubgraphClient {
    pub dex: String,
    pub amm: Amm,
    pub supports_get_all_pools_with_tvl: bool,
    fee_unit: Option<f64>,
    client: SubgraphClient,
}

impl ConcentratedAmmSubgraphClient {
    pub fn new(
        dex: String,
        amm: Amm,
        fee_unit: Option<f64>,
        supports_get_all_pools_with_tvl: bool,
        endpoint: String,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            dex: dex.clone(),
            amm,
            supports_get_all_pools_with_tvl,
            fee_unit,
            client: SubgraphClient::new(endpoint.clone(), SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)?,
        })
    }
}

#[async_trait::async_trait]
impl AmmSubgraphClient for ConcentratedAmmSubgraphClient {
    fn dex(&self) -> String {
        self.dex.clone()
    }

    fn supports_get_all_pools_with_tvl(&self) -> bool {
        self.supports_get_all_pools_with_tvl
    }

    async fn fetch_partially_resolved_pools_by_addresses(
        &self,
        addresses: Vec<Address>,
    ) -> Result<HashMap<Address, PartiallyResolvedAmmPool>, Box<dyn std::error::Error + Sync + Send>>
    {
        let mut pools = HashMap::new();
        let mut last_id = Address::ZERO;

        let addresses: Vec<SerdeAddress> = addresses.into_iter().map(SerdeAddress).collect();
        loop {
            let subgraph_pools = self
                .client
                .query(AmmPoolsByAddressQuery::build(
                    AmmPoolsByAddressQueryVariables {
                        page_size: Some(SUBGRAPH_PAGE_SIZE),
                        last_id: Some(SerdeAddress(last_id)),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await
                .map_err(ConcentratedAmmSubgraphClientError::Fetch)?
                .pools;

            last_id = if subgraph_pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                subgraph_pools.last().unwrap().id.0
            };

            for pool in subgraph_pools.into_iter() {
                pools.insert(
                    pool.id.0,
                    PartiallyResolvedAmmPool {
                        dex: self.dex.clone(),
                        amm: self.amm,
                        token_addresses: vec![pool.token0.id.0, pool.token1.id.0],
                        fee: convert_subgraph_fee(pool.fee, self.fee_unit)
                            .map_err(ConcentratedAmmSubgraphClientError::ConvertFee)?,
                    },
                );
            }

            if last_id.is_zero() {
                break;
            }
        }

        Ok(pools)
    }

    async fn fetch_priceable_pools_by_tokens(
        &self,
        base_token_addresses: Vec<Address>,
        quote_token_addresses: Vec<Address>,
    ) -> Result<Vec<PriceableAmmPool>, Box<dyn std::error::Error + Sync + Send>> {
        let mut priceable_pools = vec![];
        let mut last_token0_pools_id = Address::ZERO;
        let mut last_token1_pools_id = Address::ZERO;

        let base_token_addresses: Vec<String> = base_token_addresses
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();
        let quote_token_addresses: Vec<String> = quote_token_addresses
            .iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();
        loop {
            let response = self
                .client
                .query(PriceableAmmPoolsByTokensQuery::build(
                    PriceableAmmPoolsByTokensQueryVariables {
                        page_size: Some(SUBGRAPH_PAGE_SIZE),
                        last_token0_pools_id: Some(SerdeAddress(last_token0_pools_id)),
                        last_token1_pools_id: Some(SerdeAddress(last_token1_pools_id)),
                        liquidity_gt: Some(SerdeU256(U256::ZERO)),
                        base_token_addresses: Some(base_token_addresses.clone()),
                        quote_token_addresses: Some(quote_token_addresses.clone()),
                    },
                ))
                .await
                .map_err(ConcentratedAmmSubgraphClientError::Fetch)?;

            if let Some(last) = response.token0_pools.last() {
                last_token0_pools_id = last.id.0.clone();
            }
            if let Some(last) = response.token1_pools.last() {
                last_token1_pools_id = last.id.0.clone();
            }

            let should_break = response.token0_pools.len() < SUBGRAPH_PAGE_SIZE as usize
                && response.token1_pools.len() < SUBGRAPH_PAGE_SIZE as usize;

            let mut pools = response.token0_pools;
            pools.extend(response.token1_pools);

            for pool in pools.into_iter() {
                priceable_pools.push(
                    convert_subgraph_pool_with_tvl(pool)
                        .map_err(ConcentratedAmmSubgraphClientError::ConvertPriceableAmmPool)?,
                );
            }

            if should_break {
                break;
            }
        }

        Ok(priceable_pools)
    }

    async fn fetch_priceable_pools_by_addresses(
        &self,
        addresses: Vec<Address>,
    ) -> Result<Vec<PriceableAmmPool>, Box<dyn std::error::Error + Sync + Send>> {
        let mut pools = vec![];
        let mut last_id = Address::ZERO;

        let addresses: Vec<SerdeAddress> = addresses.into_iter().map(SerdeAddress).collect();
        loop {
            let subgraph_pools = self
                .client
                .query(PriceableAmmPoolsByAddressesQuery::build(
                    PriceableAmmPoolsByAddressesQueryVariables {
                        page_size: Some(SUBGRAPH_PAGE_SIZE),
                        last_id: Some(SerdeAddress(last_id)),
                        liquidity_gt: Some(SerdeU256(U256::ZERO)),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await
                .map_err(ConcentratedAmmSubgraphClientError::Fetch)?
                .pools;

            last_id = if subgraph_pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                subgraph_pools.last().unwrap().id.0
            };

            for pool in subgraph_pools.into_iter() {
                pools.push(
                    convert_subgraph_pool_with_tvl(pool)
                        .map_err(ConcentratedAmmSubgraphClientError::ConvertPriceableAmmPool)?,
                );
            }

            if last_id.is_zero() {
                break;
            }
        }

        Ok(pools)
    }

    async fn fetch_priceable_pools_containing_tokens(
        &self,
        addresses: Vec<Address>,
    ) -> Result<Vec<FullPriceableAmmPool>, Box<dyn std::error::Error + Sync + Send>> {
        if !self.supports_get_all_pools_with_tvl {
            Err(ConcentratedAmmSubgraphClientError::Unsupported)?;
        }

        let mut full_priceable_pools = vec![];
        let mut last_token0_pool_id = Address::ZERO;
        let mut last_token1_pool_id = Address::ZERO;

        let addresses: Vec<String> = addresses
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();
        loop {
            let response = self
                .client
                .query(FullPriceableAmmPoolsContainingTokensQuery::build(
                    FullPriceableAmmPoolsContainingTokensQueryVariables {
                        page_size: Some(SUBGRAPH_PAGE_SIZE),
                        last_token0_pool_id: Some(SerdeAddress(last_token0_pool_id)),
                        last_token1_pool_id: Some(SerdeAddress(last_token1_pool_id)),
                        liquidity_gt: Some(SerdeU256(U256::ZERO)),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await
                .map_err(ConcentratedAmmSubgraphClientError::Fetch)?;

            if let Some(last) = response.token0_pools.last() {
                last_token0_pool_id = last.id.0.clone();
            }
            if let Some(last) = response.token1_pools.last() {
                last_token1_pool_id = last.id.0.clone();
            }

            let should_break = response.token0_pools.len() < SUBGRAPH_PAGE_SIZE as usize
                && response.token1_pools.len() < SUBGRAPH_PAGE_SIZE as usize;

            let mut pools = response.token0_pools;
            pools.extend(response.token1_pools);

            for pool in pools.into_iter() {
                full_priceable_pools.push(
                    convert_full_subgraph_priceable_pool(
                        pool,
                        self.dex.clone(),
                        self.amm,
                        self.fee_unit,
                    )
                    .map_err(ConcentratedAmmSubgraphClientError::ConvertFullPriceableAmmPool)?,
                );
            }

            if should_break {
                break;
            }
        }

        Ok(full_priceable_pools)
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
pub enum ConvertFullSubgraphTokenError {
    #[error("Could not convert decimals")]
    Decimals(#[source] FromUintError<i32>),
    #[error("Could not convert TVL")]
    Tvl(#[source] ConvertTvlError),
}

fn convert_full_subgraph_token(
    token: FullSubgraphToken,
    tvl: U256,
) -> Result<FullTokenWithTvl, ConvertFullSubgraphTokenError> {
    let decimals = token
        .decimals
        .0
        .try_into()
        .map_err(ConvertFullSubgraphTokenError::Decimals)?;

    Ok(FullTokenWithTvl {
        address: token.id.0,
        decimals,
        name: token.name,
        symbol: token.symbol,
        tvl: convert_tvl(decimals, tvl).map_err(ConvertFullSubgraphTokenError::Tvl)?,
    })
}

#[derive(Error, Debug)]
pub enum ConvertSubgraphPriceableAmmPoolError {
    #[error("Could not convert decimals")]
    Decimals(#[source] FromUintError<i32>),
    #[error("Could not convert TVL")]
    Tvl(#[source] ConvertTvlError),
}

fn convert_subgraph_pool_with_tvl(
    pool: SubgraphPriceableAmmPool,
) -> Result<PriceableAmmPool, ConvertSubgraphPriceableAmmPoolError> {
    let decimals = pool
        .token0
        .decimals
        .0
        .try_into()
        .map_err(ConvertSubgraphPriceableAmmPoolError::Decimals)?;

    let token0 = TokenWithTvl {
        address: pool.token0.id.0,
        tvl: convert_tvl(decimals, pool.token0_tvl.0)
            .map_err(ConvertSubgraphPriceableAmmPoolError::Tvl)?,
    };

    let decimals = pool
        .token1
        .decimals
        .0
        .try_into()
        .map_err(ConvertSubgraphPriceableAmmPoolError::Decimals)?;

    let token1 = TokenWithTvl {
        address: pool.token1.id.0,
        tvl: convert_tvl(decimals, pool.token1_tvl.0)
            .map_err(ConvertSubgraphPriceableAmmPoolError::Tvl)?,
    };

    Ok(PriceableAmmPool::Concentrated(
        ConcentratedPriceableAmmPool {
            address: pool.id.0,
            token0,
            token1,
            price: pool.price.0,
        },
    ))
}

#[derive(Error, Debug)]
pub enum ConvertFullSubgraphPriceableAmmPoolError {
    #[error("Could not convert decimals")]
    Token(#[source] ConvertFullSubgraphTokenError),
    #[error("Could not convert fees")]
    Fee(#[source] FromUintError<u32>),
}

fn convert_full_subgraph_priceable_pool(
    pool: FullSubgraphPriceableAmmPool,
    dex: String,
    amm: Amm,
    fee_unit: Option<f64>,
) -> Result<FullPriceableAmmPool, ConvertFullSubgraphPriceableAmmPoolError> {
    Ok(FullPriceableAmmPool::Concentrated(
        ConcentratedFullPriceableAmmPool {
            dex,
            amm,
            address: pool.id.0,
            token0: convert_full_subgraph_token(pool.token0, pool.token0_tvl.0)
                .map_err(ConvertFullSubgraphPriceableAmmPoolError::Token)?,
            token1: convert_full_subgraph_token(pool.token1, pool.token1_tvl.0)
                .map_err(ConvertFullSubgraphPriceableAmmPoolError::Token)?,
            price: pool.price.0,
            fee: convert_subgraph_fee(pool.fee, fee_unit)
                .map_err(ConvertFullSubgraphPriceableAmmPoolError::Fee)?,
        },
    ))
}
