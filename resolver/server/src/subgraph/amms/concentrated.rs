use std::collections::HashMap;

use alloy::{
    hex::ToHexExt,
    primitives::{aliases::U24, keccak256, ruint::FromUintError, Address, U256},
    sol_types::{
        sol_data::{Address as SolAddress, Uint as SolUint},
        SolType,
    },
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

use crate::types::PoolAddressAlgorithm;

use super::{
    convert_subgraph_fee, convert_tvl, sorted_unique_addresses_combinations, AmmSubgraphClient,
    ConcentratedPriceableAmmPool, ConvertTvlError, PriceableAmmPool, TokenWithTvl,
    SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT,
};

#[derive(Error, Debug)]
pub enum ConcentratedAmmSubgraphClientError {
    #[error("Could not fetch data from the subgraph")]
    Fetch(#[source] SubgraphQueryError),
    #[error("Could not convert subgraph priceable pool")]
    ConvertPriceableAmmPool(#[source] ConvertPriceableAmmPoolError),
    #[error("This AMM does not support fetching all pools with TVL")]
    Unsupported,
}

// shared query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: SerdeAddress,
    pub decimals: SerdeU256,
    pub symbol: String,
    pub name: String,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Pool")]
struct SubgraphPriceableAmmPool {
    id: SerdeAddress,
    token0: SubgraphToken,
    token1: SubgraphToken,
    token0_tvl: SerdeU256,
    token1_tvl: SerdeU256,
    price: SerdeF64,
    fee: SerdeU256,
}

// priceable pools by addresses query structs

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsByAddressesQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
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
        where: { id_gt: $last_id, id_in: $addresses }
    )]
    pools: Vec<SubgraphPriceableAmmPool>,
}

// priceable pools by tokens query

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsByTokensQueryVariables {
    page_size: Option<i32>,
    last_token0_pools_id: Option<SerdeAddress>,
    last_token1_pools_id: Option<SerdeAddress>,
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
            token0_in: $quote_token_addresses,
            token1_in: $base_token_addresses
        }
    )]
    #[cynic(rename = "pools")]
    token1_pools: Vec<SubgraphPriceableAmmPool>,
}

// all priceable pools query structs

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsContainingTokensQueryVariables {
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
    variables = "PriceableAmmPoolsContainingTokensQueryVariables"
)]
struct PriceableAmmPoolsContainingTokensQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_token0_pool_id, liquidity_gt: $liquidity_gt, token0_in: $addresses }
    )]
    #[cynic(rename = "pools")]
    token0_pools: Vec<SubgraphPriceableAmmPool>,
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_token1_pool_id, liquidity_gt: $liquidity_gt, token1_in: $addresses }
    )]
    #[cynic(rename = "pools")]
    token1_pools: Vec<SubgraphPriceableAmmPool>,
}

pub struct ConcentratedAmmSubgraphClient {
    pub dex: String,
    pub amm: Amm,
    pub supports_get_all_pools_with_tvl: bool,
    pool_address_algorithm: Option<PoolAddressAlgorithm>,
    fee_unit: Option<u32>,
    client: SubgraphClient,
}

impl ConcentratedAmmSubgraphClient {
    pub fn new(
        dex: String,
        amm: Amm,
        fee_unit: Option<u32>,
        supports_get_all_pools_with_tvl: bool,
        pool_address_algorithm: Option<PoolAddressAlgorithm>,
        endpoint: String,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            dex: dex.clone(),
            amm,
            supports_get_all_pools_with_tvl,
            pool_address_algorithm,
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
                .query(PriceableAmmPoolsByAddressesQuery::build(
                    PriceableAmmPoolsByAddressesQueryVariables {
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
                    convert_priceable_amm_pool(pool, self.dex.clone(), self.amm, self.fee_unit)
                        .map_err(ConcentratedAmmSubgraphClientError::ConvertPriceableAmmPool)?,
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

        if let Some(ref pool_address_algorithm) = self.pool_address_algorithm {
            let address_combinations =
                sorted_unique_addresses_combinations(base_token_addresses, quote_token_addresses);

            let pool_addresses = match pool_address_algorithm {
                PoolAddressAlgorithm::DeterministicFeeTiers {
                    deployer,
                    init_code_hash,
                    fee_tiers,
                } => {
                    let mut pool_addresses = vec![];

                    type Salt = (SolAddress, SolAddress, SolUint<24>);
                    for (address0, address1) in address_combinations {
                        for fee_tier in fee_tiers {
                            let converted_fee_tier: U24 = (*fee_tier).try_into()?;
                            let computed_address = deployer.create2(
                                keccak256(Salt::abi_encode(&(
                                    address0,
                                    address1,
                                    converted_fee_tier,
                                ))),
                                init_code_hash,
                            );
                            pool_addresses.push(computed_address);
                        }
                    }

                    pool_addresses
                }
                PoolAddressAlgorithm::DynamicFee {
                    deployer,
                    init_code_hash,
                } => {
                    type Salt = (SolAddress, SolAddress);

                    address_combinations
                        .into_iter()
                        .map(|(address0, address1)| {
                            deployer.create2(
                                keccak256(Salt::abi_encode(&(address0, address1))),
                                init_code_hash,
                            )
                        })
                        .collect()
                }
            };

            return self
                .fetch_priceable_pools_by_addresses(pool_addresses)
                .await;
        }

        let mut priceable_pools = HashMap::new();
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
                        base_token_addresses: Some(base_token_addresses.clone()),
                        quote_token_addresses: Some(quote_token_addresses.clone()),
                    },
                ))
                .await
                .map_err(ConcentratedAmmSubgraphClientError::Fetch)?;

            if let Some(last) = response.token0_pools.last() {
                last_token0_pools_id = last.id.0;
            }
            if let Some(last) = response.token1_pools.last() {
                last_token1_pools_id = last.id.0;
            }

            let should_break = response.token0_pools.len() < SUBGRAPH_PAGE_SIZE as usize
                && response.token1_pools.len() < SUBGRAPH_PAGE_SIZE as usize;

            let mut pools = response.token0_pools;
            pools.extend(response.token1_pools);

            for pool in pools.into_iter() {
                priceable_pools.insert(
                    pool.id.0,
                    convert_priceable_amm_pool(pool, self.dex.clone(), self.amm, self.fee_unit)
                        .map_err(ConcentratedAmmSubgraphClientError::ConvertPriceableAmmPool)?,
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
            Err(ConcentratedAmmSubgraphClientError::Unsupported)?;
        }

        let mut priceable_pools = HashMap::new();
        let mut last_token0_pool_id = Address::ZERO;
        let mut last_token1_pool_id = Address::ZERO;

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
                        last_token0_pool_id: Some(SerdeAddress(last_token0_pool_id)),
                        last_token1_pool_id: Some(SerdeAddress(last_token1_pool_id)),
                        liquidity_gt: Some(SerdeU256(U256::ZERO)),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await
                .map_err(ConcentratedAmmSubgraphClientError::Fetch)?;

            if let Some(last) = response.token0_pools.last() {
                last_token0_pool_id = last.id.0;
            }
            if let Some(last) = response.token1_pools.last() {
                last_token1_pool_id = last.id.0;
            }

            let should_break = response.token0_pools.len() < SUBGRAPH_PAGE_SIZE as usize
                && response.token1_pools.len() < SUBGRAPH_PAGE_SIZE as usize;

            let mut pools = response.token0_pools;
            pools.extend(response.token1_pools);

            for pool in pools.into_iter() {
                priceable_pools.insert(
                    pool.id.0,
                    convert_priceable_amm_pool(pool, self.dex.clone(), self.amm, self.fee_unit)
                        .map_err(ConcentratedAmmSubgraphClientError::ConvertPriceableAmmPool)?,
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
    Ok(PriceableAmmPool::Concentrated(
        ConcentratedPriceableAmmPool {
            dex,
            amm,
            address: pool.id.0,
            token0: convert_subgraph_token(pool.token0, pool.token0_tvl.0)
                .map_err(ConvertPriceableAmmPoolError::Token)?,
            token1: convert_subgraph_token(pool.token1, pool.token1_tvl.0)
                .map_err(ConvertPriceableAmmPoolError::Token)?,
            price: pool.price.0,
            fee: convert_subgraph_fee(pool.fee, fee_unit)
                .map_err(ConvertPriceableAmmPoolError::Fee)?,
        },
    ))
}
