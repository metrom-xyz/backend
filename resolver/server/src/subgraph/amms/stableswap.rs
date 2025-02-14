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
    convert_subgraph_fee, convert_tvl, AmmSubgraphClient, ConvertTvlError, PriceableAmmPool,
    StableSwapPriceableAmmPool, TokenWithTvl, SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE,
    SUBGRAPH_TIMEOUT,
};

#[derive(Error, Debug)]
pub enum StableSwapAmmSubgraphClientError {
    #[error("Could not fetch data from the subgraph")]
    Fetch(#[source] SubgraphQueryError),
    #[error("Could not convert subgraph priceable pool")]
    ConvertPriceableAmmPool(#[source] ConvertPriceableAmmPoolError),
    #[error("This AMM does not support fetching all pools with TVL")]
    Unsupported,
}

// shared query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "stableswap-amm-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: SerdeAddress,
    pub decimals: SerdeU256,
    pub symbol: String,
    pub name: String,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "stableswap-amm-subgraph", graphql_type = "Pool")]
struct SubgraphPriceableAmmPool {
    id: SerdeAddress,
    token0: SubgraphToken,
    token1: SubgraphToken,
    token2: Option<SubgraphToken>,
    token0_tvl: SerdeU256,
    token1_tvl: SerdeU256,
    token2_tvl: Option<SerdeU256>,
    fee: SerdeU256,
}

// pools by addresses query structs

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsByAddressQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
    addresses: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "stableswap-amm-subgraph",
    graphql_type = "Query",
    variables = "PriceableAmmPoolsByAddressQueryVariables"
)]
struct PriceableAmmPoolsByAddressQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id, id_in: $addresses })]
    pools: Vec<SubgraphPriceableAmmPool>,
}

// priceable pools by tokens query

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

// all priceable pools query structs

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsContainingTokensQueryVariables {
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
    variables = "PriceableAmmPoolsContainingTokensQueryVariables"
)]
struct PriceableAmmPoolsContainingTokensQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_token0_pools_id, liquidity_gt: $liquidity_gt, token0_in: $addresses }
    )]
    #[cynic(rename = "pools")]
    token0_pools: Vec<SubgraphPriceableAmmPool>,
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_token1_pools_id, liquidity_gt: $liquidity_gt, token1_in: $addresses }
    )]
    #[cynic(rename = "pools")]
    token1_pools: Vec<SubgraphPriceableAmmPool>,
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_token2_pools_id, liquidity_gt: $liquidity_gt, token2_in: $addresses }
    )]
    #[cynic(rename = "pools")]
    token2_pools: Vec<SubgraphPriceableAmmPool>,
}

pub struct StableSwapAmmSubgraphClient {
    pub dex: String,
    pub amm: Amm,
    pub supports_get_all_pools_with_tvl: bool,
    fee_unit: Option<u32>,
    client: SubgraphClient,
}

impl StableSwapAmmSubgraphClient {
    pub fn new(
        dex: String,
        amm: Amm,
        fee_unit: Option<u32>,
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

    async fn fetch_priceable_pools_by_addresses(
        &self,
        addresses: Vec<Address>,
    ) -> Result<HashMap<Address, PriceableAmmPool>, Box<dyn std::error::Error + Sync + Send>> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        let mut pools = HashMap::new();
        let mut last_id = Address::ZERO;

        let addresses: Vec<SerdeAddress> = addresses.into_iter().map(SerdeAddress).collect();
        loop {
            let subgraph_pools = self
                .client
                .query(PriceableAmmPoolsByAddressQuery::build(
                    PriceableAmmPoolsByAddressQueryVariables {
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
                pools.insert(
                    pool.id.0,
                    convert_priceable_amm_pool(pool, self.dex.clone(), self.amm, self.fee_unit)
                        .map_err(StableSwapAmmSubgraphClientError::ConvertPriceableAmmPool)?,
                );
            }

            if last_id == Address::ZERO {
                break;
            }
        }

        Ok(pools)
    }

    async fn fetch_priceable_pools_by_tokens(
        &self,
        base_token_addresses: Vec<Address>,
        quote_token_addresses: Vec<Address>,
    ) -> Result<HashMap<Address, PriceableAmmPool>, Box<dyn std::error::Error + Sync + Send>> {
        if base_token_addresses.is_empty() || quote_token_addresses.is_empty() {
            return Ok(HashMap::new());
        }

        let mut priceable_pools = HashMap::new();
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
                last_p0_id = last.id.0;
            }
            if let Some(last) = response.p1.last() {
                last_p1_id = last.id.0;
            }
            if let Some(last) = response.p2.last() {
                last_p2_id = last.id.0;
            }
            if let Some(last) = response.p3.last() {
                last_p3_id = last.id.0;
            }
            if let Some(last) = response.p4.last() {
                last_p4_id = last.id.0;
            }
            if let Some(last) = response.p5.last() {
                last_p5_id = last.id.0;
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
                priceable_pools.insert(
                    pool.id.0,
                    convert_priceable_amm_pool(pool, self.dex.clone(), self.amm, self.fee_unit)
                        .map_err(StableSwapAmmSubgraphClientError::ConvertPriceableAmmPool)?,
                );
            }

            if should_break {
                break;
            }
        }

        Ok(priceable_pools)
    }

    async fn fetch_priceable_pools_containing_tokens(
        &self,
        addresses: Vec<Address>,
    ) -> Result<HashMap<Address, PriceableAmmPool>, Box<dyn std::error::Error + Sync + Send>> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        if !self.supports_get_all_pools_with_tvl {
            Err(StableSwapAmmSubgraphClientError::Unsupported)?;
        }

        let mut priceable_pools = HashMap::new();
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
                .query(PriceableAmmPoolsContainingTokensQuery::build(
                    PriceableAmmPoolsContainingTokensQueryVariables {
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
                last_token0_pools_id = last.id.0;
            }
            if let Some(last) = response.token1_pools.last() {
                last_token1_pools_id = last.id.0;
            }
            if let Some(last) = response.token2_pools.last() {
                last_token2_pools_id = last.id.0;
            }

            let should_break = response.token0_pools.len() < SUBGRAPH_PAGE_SIZE as usize
                && response.token1_pools.len() < SUBGRAPH_PAGE_SIZE as usize
                && response.token2_pools.len() < SUBGRAPH_PAGE_SIZE as usize;

            let mut pools = response.token0_pools;
            pools.extend(response.token1_pools);
            pools.extend(response.token2_pools);

            for pool in pools.into_iter() {
                priceable_pools.insert(
                    pool.id.0,
                    convert_priceable_amm_pool(pool, self.dex.clone(), self.amm, self.fee_unit)
                        .map_err(StableSwapAmmSubgraphClientError::ConvertPriceableAmmPool)?,
                );
            }

            if should_break {
                break;
            }
        }

        Ok(priceable_pools)
    }
}

#[derive(Error, Debug)]
pub enum ConvertSubgraphTokenError {
    #[error("Could not convert decimals")]
    Decimals(#[source] FromUintError<i32>),
    #[error("Could not convert TVL")]
    Tvl(#[source] ConvertTvlError),
}

fn convert_subgraph_token(
    token: SubgraphToken,
    tvl: U256,
) -> Result<TokenWithTvl, ConvertSubgraphTokenError> {
    let decimals = token
        .decimals
        .0
        .try_into()
        .map_err(ConvertSubgraphTokenError::Decimals)?;

    Ok(TokenWithTvl {
        address: token.id.0,
        decimals,
        name: token.name,
        symbol: token.symbol,
        tvl: convert_tvl(decimals, tvl).map_err(ConvertSubgraphTokenError::Tvl)?,
    })
}

#[derive(Error, Debug)]
pub enum ConvertPriceableAmmPoolError {
    #[error("Could not convert decimals")]
    Token(#[source] ConvertSubgraphTokenError),
    #[error("Could not convert fees")]
    Fee(#[source] FromUintError<u32>),
}

fn convert_priceable_amm_pool(
    pool: SubgraphPriceableAmmPool,
    dex: String,
    amm: Amm,
    fee_unit: Option<u32>,
) -> Result<PriceableAmmPool, ConvertPriceableAmmPoolError> {
    let token2 = if let Some(token2) = pool.token2 {
        if let Some(token2_tvl) = pool.token2_tvl {
            Some(
                convert_subgraph_token(token2, token2_tvl.0)
                    .map_err(ConvertPriceableAmmPoolError::Token)?,
            )
        } else {
            None
        }
    } else {
        None
    };

    Ok(PriceableAmmPool::StableSwap(StableSwapPriceableAmmPool {
        dex,
        amm,
        address: pool.id.0,
        token0: convert_subgraph_token(pool.token0, pool.token0_tvl.0)
            .map_err(ConvertPriceableAmmPoolError::Token)?,
        token1: convert_subgraph_token(pool.token1, pool.token1_tvl.0)
            .map_err(ConvertPriceableAmmPoolError::Token)?,
        token2,
        fee: convert_subgraph_fee(pool.fee, fee_unit).map_err(ConvertPriceableAmmPoolError::Fee)?,
    }))
}
