use std::collections::HashMap;

use alloy::{
    hex::ToHexExt,
    primitives::{ruint::FromUintError, Address, U256},
};
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{stableswap_amm_subgraph_schema as schema, SerdeAddress, SerdeU256},
    types::amm::Amm,
};
use thiserror::Error;

use super::{
    convert_tvl, AmmSubgraphClient, ConvertTvlError, FullPriceableAmmPool, FullTokenWithTvl,
    PartiallyResolvedAmmPool, PriceableAmmPool, StableSwapFullPriceableAmmPool,
    StableSwapPriceableAmmPool, TokenWithTvl, SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE,
    SUBGRAPH_TIMEOUT,
};

#[derive(Error, Debug)]
pub enum StableSwapAmmSubgraphClientError {
    #[error("Could not fetch data from the subgraph")]
    Fetch(#[source] SubgraphQueryError),
    #[error("Could not convert fee to u32")]
    ConvertFee(#[source] FromUintError<u32>),
    #[error("Could not convert full subgraph token")]
    ConvertFullSubgraphToken(#[source] ConvertFullSubgraphTokenError),
    #[error("Could not convert subgraph priceable pool")]
    ConvertPriceableAmmPool(#[source] ConvertSubgraphPriceableAmmPoolError),
    #[error("This AMM does not support fetching all pools with TVL")]
    Unsupported,
}

// shared query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "stableswap-amm-subgraph", graphql_type = "Token")]
pub struct FullSubgraphToken {
    pub id: SerdeAddress,
    pub decimals: SerdeU256,
    pub symbol: String,
    pub name: String,
}

// pools by addresses query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "stableswap-amm-subgraph", graphql_type = "Token")]
pub struct WrappedTokenAddress {
    pub id: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "stableswap-amm-subgraph", graphql_type = "Pool")]
struct SubgraphAmmPool {
    id: SerdeAddress,
    token0: WrappedTokenAddress,
    token1: WrappedTokenAddress,
    token2: Option<WrappedTokenAddress>,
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
    schema = "stableswap-amm-subgraph",
    graphql_type = "Query",
    variables = "AmmPoolsByAddressQueryVariables"
)]
struct AmmPoolsByAddressQuery {
    #[arguments(where: { id_in: $addresses })]
    pools: Vec<SubgraphAmmPool>,
}

// priceable pools by tokens query

#[derive(QueryFragment, Debug)]
#[cynic(schema = "stableswap-amm-subgraph", graphql_type = "Token")]
pub struct SubgraphPriceableAmmPoolToken {
    pub id: SerdeAddress,
    pub decimals: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "stableswap-amm-subgraph", graphql_type = "Pool")]
pub struct SubgraphPriceableAmmPool {
    pub id: SerdeAddress,
    pub token0: SubgraphPriceableAmmPoolToken,
    pub token1: SubgraphPriceableAmmPoolToken,
    pub token2: Option<SubgraphPriceableAmmPoolToken>,
    pub token0_tvl: SerdeU256,
    pub token1_tvl: SerdeU256,
    pub token2_tvl: Option<SerdeU256>,
}

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsByTokensQueryVariables {
    page_size: Option<i32>,
    last_p0_id: Option<SerdeAddress>,
    last_p1_id: Option<SerdeAddress>,
    last_p2_id: Option<SerdeAddress>,
    last_p3_id: Option<SerdeAddress>,
    last_p4_id: Option<SerdeAddress>,
    last_p5_id: Option<SerdeAddress>,
    base_token_addresses: Option<Vec<String>>,
    quote_token_addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "stableswap-amm-subgraph",
    graphql_type = "Query",
    variables = "PriceableAmmPoolsByTokensQueryVariables"
)]
struct PriceableAmmPoolsByTokensQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_p0_id,
            token0_in: $base_token_addresses,
            token1_in: $quote_token_addresses,
        }
    )]
    #[cynic(rename = "pools")]
    p0: Vec<SubgraphPriceableAmmPool>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_p1_id,
            token0_in: $base_token_addresses,
            token2_in: $quote_token_addresses,
        }
    )]
    #[cynic(rename = "pools")]
    p1: Vec<SubgraphPriceableAmmPool>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_p2_id,
            token1_in: $base_token_addresses,
            token0_in: $quote_token_addresses,
        }
    )]
    #[cynic(rename = "pools")]
    p2: Vec<SubgraphPriceableAmmPool>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_p3_id,
            token1_in: $base_token_addresses,
            token2_in: $quote_token_addresses,
        }
    )]
    #[cynic(rename = "pools")]
    p3: Vec<SubgraphPriceableAmmPool>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_p4_id,
            token2_in: $base_token_addresses,
            token0_in: $quote_token_addresses,
        }
    )]
    #[cynic(rename = "pools")]
    p4: Vec<SubgraphPriceableAmmPool>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_p5_id,
            token2_in: $base_token_addresses,
            token1_in: $quote_token_addresses,
        }
    )]
    #[cynic(rename = "pools")]
    p5: Vec<SubgraphPriceableAmmPool>,
}

// priceable pools by addresses query struct

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsByAddressesQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
    addresses: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "stableswap-amm-subgraph",
    graphql_type = "Query",
    variables = "PriceableAmmPoolsByAddressesQueryVariables"
)]
struct PriceableAmmPoolsByAddressesQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id, id_in: $addresses })]
    pools: Vec<SubgraphPriceableAmmPool>,
}

// all priceable pools query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "stableswap-amm-subgraph", graphql_type = "Pool")]
struct FullSubgraphPriceableAmmPool {
    id: SerdeAddress,
    token0: FullSubgraphToken,
    token1: FullSubgraphToken,
    token2: Option<FullSubgraphToken>,
    token0_tvl: SerdeU256,
    token1_tvl: SerdeU256,
    token2_tvl: Option<SerdeU256>,
    fee: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct FullPriceableAmmPoolsContainingTokensQueryVariables {
    page_size: Option<i32>,
    last_token0_pools_id: Option<SerdeAddress>,
    last_token1_pools_id: Option<SerdeAddress>,
    last_token2_pools_id: Option<SerdeAddress>,
    liquidity_gt: Option<SerdeU256>,
    addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "stableswap-amm-subgraph",
    graphql_type = "Query",
    variables = "FullPriceableAmmPoolsContainingTokensQueryVariables"
)]
struct FullPriceableAmmPoolsContainingTokensQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_token0_pools_id, liquidity_gt: $liquidity_gt, token0_in: $addresses }
    )]
    #[cynic(rename = "pools")]
    token0_pools: Vec<FullSubgraphPriceableAmmPool>,
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_token1_pools_id, liquidity_gt: $liquidity_gt, token1_in: $addresses }
    )]
    #[cynic(rename = "pools")]
    token1_pools: Vec<FullSubgraphPriceableAmmPool>,
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_token2_pools_id, liquidity_gt: $liquidity_gt, token2_in: $addresses }
    )]
    #[cynic(rename = "pools")]
    token2_pools: Vec<FullSubgraphPriceableAmmPool>,
}

pub struct StableSwapAmmSubgraphClient {
    pub dex: String,
    pub amm: Amm,
    pub supports_get_all_pools_with_tvl: bool,
    fee_unit: Option<f64>,
    client: SubgraphClient,
}

impl StableSwapAmmSubgraphClient {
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
impl AmmSubgraphClient for StableSwapAmmSubgraphClient {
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
                .map_err(StableSwapAmmSubgraphClientError::Fetch)?
                .pools;

            last_id = if subgraph_pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                subgraph_pools.last().unwrap().id.0
            };

            for pool in subgraph_pools.into_iter() {
                let mut token_addresses = vec![pool.token0.id.0, pool.token1.id.0];
                if let Some(token2) = pool.token2 {
                    token_addresses.push(token2.id.0);
                }

                pools.insert(
                    pool.id.0,
                    PartiallyResolvedAmmPool {
                        dex: self.dex.clone(),
                        amm: self.amm,
                        token_addresses,
                        fee: convert_subgraph_fee(pool.fee, self.fee_unit)
                            .map_err(StableSwapAmmSubgraphClientError::ConvertFee)?,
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
        let mut last_p0_id = Address::ZERO;
        let mut last_p1_id = Address::ZERO;
        let mut last_p2_id = Address::ZERO;
        let mut last_p3_id = Address::ZERO;
        let mut last_p4_id = Address::ZERO;
        let mut last_p5_id = Address::ZERO;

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
                        last_p0_id: Some(SerdeAddress(last_p0_id)),
                        last_p1_id: Some(SerdeAddress(last_p1_id)),
                        last_p2_id: Some(SerdeAddress(last_p2_id)),
                        last_p3_id: Some(SerdeAddress(last_p3_id)),
                        last_p4_id: Some(SerdeAddress(last_p4_id)),
                        last_p5_id: Some(SerdeAddress(last_p5_id)),
                        base_token_addresses: Some(base_token_addresses.clone()),
                        quote_token_addresses: Some(quote_token_addresses.clone()),
                    },
                ))
                .await
                .map_err(StableSwapAmmSubgraphClientError::Fetch)?;

            if let Some(last) = response.p0.last() {
                last_p0_id = last.id.0.clone();
            }
            if let Some(last) = response.p1.last() {
                last_p1_id = last.id.0.clone();
            }
            if let Some(last) = response.p2.last() {
                last_p2_id = last.id.0.clone();
            }
            if let Some(last) = response.p3.last() {
                last_p3_id = last.id.0.clone();
            }
            if let Some(last) = response.p4.last() {
                last_p4_id = last.id.0.clone();
            }
            if let Some(last) = response.p5.last() {
                last_p5_id = last.id.0.clone();
            }

            let should_break = response.p0.len() < SUBGRAPH_PAGE_SIZE as usize
                && response.p1.len() < SUBGRAPH_PAGE_SIZE as usize
                && response.p2.len() < SUBGRAPH_PAGE_SIZE as usize
                && response.p3.len() < SUBGRAPH_PAGE_SIZE as usize
                && response.p4.len() < SUBGRAPH_PAGE_SIZE as usize
                && response.p5.len() < SUBGRAPH_PAGE_SIZE as usize;

            let mut pools = response.p0;
            pools.extend(response.p1);
            pools.extend(response.p2);
            pools.extend(response.p3);
            pools.extend(response.p4);
            pools.extend(response.p5);

            for pool in pools.into_iter() {
                priceable_pools.push(
                    convert_subgraph_pool_with_tvl(pool)
                        .map_err(StableSwapAmmSubgraphClientError::ConvertPriceableAmmPool)?,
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
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await
                .map_err(StableSwapAmmSubgraphClientError::Fetch)?
                .pools;

            last_id = if subgraph_pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                subgraph_pools.last().unwrap().id.0
            };

            for pool in subgraph_pools.into_iter() {
                pools.push(
                    convert_subgraph_pool_with_tvl(pool)
                        .map_err(StableSwapAmmSubgraphClientError::ConvertPriceableAmmPool)?,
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
            Err(StableSwapAmmSubgraphClientError::Unsupported)?;
        }

        let mut full_priceable_pools = vec![];
        let mut last_token0_pools_id = Address::ZERO;
        let mut last_token1_pools_id = Address::ZERO;
        let mut last_token2_pools_id = Address::ZERO;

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
                        last_token0_pools_id: Some(SerdeAddress(last_token0_pools_id)),
                        last_token1_pools_id: Some(SerdeAddress(last_token1_pools_id)),
                        last_token2_pools_id: Some(SerdeAddress(last_token2_pools_id)),
                        liquidity_gt: Some(SerdeU256(U256::ZERO)),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await
                .map_err(StableSwapAmmSubgraphClientError::Fetch)?;

            if let Some(last) = response.token0_pools.last() {
                last_token0_pools_id = last.id.0.clone();
            }
            if let Some(last) = response.token1_pools.last() {
                last_token1_pools_id = last.id.0.clone();
            }
            if let Some(last) = response.token2_pools.last() {
                last_token2_pools_id = last.id.0.clone();
            }

            let should_break = response.token0_pools.len() < SUBGRAPH_PAGE_SIZE as usize
                && response.token1_pools.len() < SUBGRAPH_PAGE_SIZE as usize
                && response.token2_pools.len() < SUBGRAPH_PAGE_SIZE as usize;

            let mut pools = response.token0_pools;
            pools.extend(response.token1_pools);
            pools.extend(response.token2_pools);

            for pool in pools.into_iter() {
                let token0 = convert_full_subgraph_token(pool.token0, pool.token0_tvl.0)
                    .map_err(StableSwapAmmSubgraphClientError::ConvertFullSubgraphToken)?;
                let token1 = convert_full_subgraph_token(pool.token1, pool.token1_tvl.0)
                    .map_err(StableSwapAmmSubgraphClientError::ConvertFullSubgraphToken)?;

                let token2 = match (pool.token2, pool.token2_tvl) {
                    (Some(token2), Some(token2_tvl)) => Some(
                        convert_full_subgraph_token(token2, token2_tvl.0)
                            .map_err(StableSwapAmmSubgraphClientError::ConvertFullSubgraphToken)?,
                    ),
                    _ => None,
                };

                full_priceable_pools.push(FullPriceableAmmPool::StableSwap(
                    StableSwapFullPriceableAmmPool {
                        dex: self.dex.clone(),
                        amm: self.amm,
                        address: pool.id.0,
                        token0,
                        token1,
                        token2,
                        fee: convert_subgraph_fee(pool.fee, self.fee_unit)
                            .map_err(StableSwapAmmSubgraphClientError::ConvertFee)?,
                    },
                ))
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

    let token2 = match (pool.token2, pool.token2_tvl) {
        (Some(token2), Some(token2_tvl)) => {
            let decimals = token2
                .decimals
                .0
                .try_into()
                .map_err(ConvertSubgraphPriceableAmmPoolError::Decimals)?;

            Some(TokenWithTvl {
                address: token2.id.0,
                tvl: convert_tvl(decimals, token2_tvl.0)
                    .map_err(ConvertSubgraphPriceableAmmPoolError::Tvl)?,
            })
        }
        _ => None,
    };

    Ok(PriceableAmmPool::StableSwap(StableSwapPriceableAmmPool {
        address: pool.id.0,
        token0,
        token1,
        token2,
    }))
}
