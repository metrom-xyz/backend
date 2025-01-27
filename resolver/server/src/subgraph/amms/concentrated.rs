use std::collections::HashMap;

use alloy::{
    hex::ToHexExt,
    primitives::{ruint::FromUintError, Address, BigIntConversionError},
};
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{
        concentrated_liquidity_amm_subgraph_schema as schema, SerdeAddress, SerdeI256, SerdeU256,
    },
    types::amm::Amm,
};
use thiserror::Error;

use super::{
    convert_tvl, pools::PoolsAmmSubgraphClient, tick_to_scaled_price, AmmSubgraphClient,
    ConcentratedFullPriceableAmmPool, ConcentratedPriceableAmmPool, ConvertTvlError,
    FullPriceableAmmPool, FullTokenWithTvl, PartiallyResolvedAmmPool, PriceableAmmPool,
    TokenWithTvl, SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT,
};

#[derive(Error, Debug)]
pub enum ConcentratedAmmSubgraphClientError {
    #[error("Could not fetch data from the subgraph")]
    Fetch(#[source] SubgraphQueryError),
    #[error("Inconsistent tokens amount: expected 2, got {0}")]
    InconsistentTokensAmount(usize),
    #[error("Could not convert tick to i32")]
    ConvertTick(#[source] BigIntConversionError),
    #[error("Could not convert decimals to i32")]
    ConvertDecimals(#[source] FromUintError<i32>),
    #[error("Could not convert fee to u32")]
    ConvertFee(#[source] FromUintError<u32>),
    #[error("Could not convert TVL")]
    ConvertTvl(#[source] ConvertTvlError),
    #[error("Could not convert subgraph priceable pool")]
    ConvertPriceableAmmPool(#[source] ConvertSubgraphPriceableAmmPoolError),
    #[error("This AMM does not support fetching all pools with TVL")]
    Unsupported,
}

// shared query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Token")]
pub struct SubgraphTokenData {
    pub id: SerdeAddress,
    pub decimals: SerdeU256,
    pub symbol: String,
    pub name: String,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "PoolToken"
)]
pub struct FullSubgraphToken {
    pub data: SubgraphTokenData,
    pub tvl: SerdeU256,
}

// priceable pools by tokens query

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Token")]
pub struct SubgraphPriceableAmmPoolTokenData {
    pub id: SerdeAddress,
    pub decimals: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "PoolToken"
)]
pub struct SubgraphPriceableAmmPoolToken {
    pub data: SubgraphPriceableAmmPoolTokenData,
    pub tvl: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Pool")]
pub struct SubgraphPriceableAmmPool {
    pub id: SerdeAddress,
    pub tokens: Vec<SubgraphPriceableAmmPoolToken>,
    pub tick: SerdeI256,
}

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsByTokensQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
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
            and: [
                { id_gt: $last_id },
                { tokens_: { data_in: $base_token_addresses } },
                { tokens_: { data_in: $quote_token_addresses } }
            ]
        }
    )]
    pools: Vec<SubgraphPriceableAmmPool>,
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
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "Query",
    variables = "PriceableAmmPoolsByAddressesQueryVariables"
)]
struct PriceableAmmPoolsByAddressesQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id, id_in: $addresses })]
    pools: Vec<SubgraphPriceableAmmPool>,
}

// all priceable pools query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Pool")]
struct FullSubgraphPriceableAmmPool {
    id: SerdeAddress,
    tokens: Vec<FullSubgraphToken>,
    tick: SerdeI256,
    fee: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct FullPriceableAmmPoolsContainingTokensQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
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
        where: { id_gt: $last_id, tokens_: { data_in: $addresses } }
    )]
    pools: Vec<FullSubgraphPriceableAmmPool>,
}

pub struct ConcentratedAmmSubgraphClient {
    pub dex: String,
    pub amm: Amm,
    pub supports_get_all_pools_with_tvl: bool,
    fee_unit: Option<f64>,
    client: SubgraphClient,
    pools_subgraph_client: PoolsAmmSubgraphClient,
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
            pools_subgraph_client: PoolsAmmSubgraphClient::new(dex, amm, fee_unit, endpoint)?,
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
        Ok(self
            .pools_subgraph_client
            .fetch_partially_resolved_pools_by_addresses(addresses)
            .await?)
    }

    async fn fetch_priceable_pools_by_tokens(
        &self,
        base_token_addresses: Vec<Address>,
        quote_token_addresses: Vec<Address>,
    ) -> Result<Vec<PriceableAmmPool>, Box<dyn std::error::Error + Sync + Send>> {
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
                .query(PriceableAmmPoolsByTokensQuery::build(
                    PriceableAmmPoolsByTokensQueryVariables {
                        page_size: Some(SUBGRAPH_PAGE_SIZE),
                        last_id: Some(SerdeAddress(last_id)),
                        base_token_addresses: Some(base_token_addresses.clone()),
                        quote_token_addresses: Some(quote_token_addresses.clone()),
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
        let mut last_id = Address::ZERO;

        let addresses: Vec<String> = addresses
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();
        loop {
            let pools = self
                .client
                .query(FullPriceableAmmPoolsContainingTokensQuery::build(
                    FullPriceableAmmPoolsContainingTokensQueryVariables {
                        page_size: Some(SUBGRAPH_PAGE_SIZE),
                        last_id: Some(SerdeAddress(last_id)),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await
                .map_err(ConcentratedAmmSubgraphClientError::Fetch)?
                .pools;

            last_id = if pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                pools.last().unwrap().id.0
            };

            for pool in pools.into_iter() {
                let tokens_amount = pool.tokens.len();
                if tokens_amount != 2 {
                    Err(
                        ConcentratedAmmSubgraphClientError::InconsistentTokensAmount(tokens_amount),
                    )?;
                }

                let tick: i32 = pool
                    .tick
                    .0
                    .try_into()
                    .map_err(ConcentratedAmmSubgraphClientError::ConvertTick)?;
                let price = 1.0001f64.powi(tick);

                let mut tokens = vec![];
                for token in pool.tokens.into_iter() {
                    let decimals = token
                        .data
                        .decimals
                        .0
                        .try_into()
                        .map_err(ConcentratedAmmSubgraphClientError::ConvertDecimals)?;

                    tokens.push(FullTokenWithTvl {
                        address: token.data.id.0,
                        decimals,
                        name: token.data.name,
                        symbol: token.data.symbol,
                        tvl: convert_tvl(decimals, token.tvl.0)
                            .map_err(ConcentratedAmmSubgraphClientError::ConvertTvl)?,
                    });
                }
                tokens.sort_by_key(|token| token.address);

                let mut tokens_iter = tokens.into_iter();

                full_priceable_pools.push(FullPriceableAmmPool::Concentrated(
                    ConcentratedFullPriceableAmmPool {
                        dex: self.dex.clone(),
                        amm: self.amm,
                        address: pool.id.0,
                        token0: tokens_iter.next().unwrap(),
                        token1: tokens_iter.next().unwrap(),
                        price,
                        fee: convert_subgraph_fee(pool.fee, self.fee_unit)
                            .map_err(ConcentratedAmmSubgraphClientError::ConvertFee)?,
                    },
                ));
            }

            if last_id.is_zero() {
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
pub enum ConvertSubgraphPriceableAmmPoolError {
    #[error("2 tokens expected, got {0}")]
    TokensAmount(usize),
    #[error("Could not convert tick")]
    Tick(#[source] BigIntConversionError),
    #[error("Could not convert decimals")]
    Decimals(#[source] FromUintError<i32>),
    #[error("Could not convert TVL")]
    Tvl(#[source] ConvertTvlError),
}

fn convert_subgraph_pool_with_tvl(
    subgraph_priceable_pool: SubgraphPriceableAmmPool,
) -> Result<PriceableAmmPool, ConvertSubgraphPriceableAmmPoolError> {
    let tokens_amount = subgraph_priceable_pool.tokens.len();
    if tokens_amount != 2 {
        Err(ConvertSubgraphPriceableAmmPoolError::TokensAmount(
            tokens_amount,
        ))?;
    }

    let mut tokens = vec![];
    for token in subgraph_priceable_pool.tokens.into_iter() {
        let decimals = token
            .data
            .decimals
            .0
            .try_into()
            .map_err(ConvertSubgraphPriceableAmmPoolError::Decimals)?;

        tokens.push(TokenWithTvl {
            address: token.data.id.0,
            decimals,
            tvl: convert_tvl(decimals, token.tvl.0)
                .map_err(ConvertSubgraphPriceableAmmPoolError::Tvl)?,
        });
    }
    tokens.sort_by_key(|token| token.address);

    let mut tokens_iter = tokens.into_iter();

    let token0 = tokens_iter.next().unwrap();
    let token1 = tokens_iter.next().unwrap();

    let tick: i32 = subgraph_priceable_pool
        .tick
        .0
        .try_into()
        .map_err(ConvertSubgraphPriceableAmmPoolError::Tick)?;
    let price = tick_to_scaled_price(tick, token0.decimals, token1.decimals);

    Ok(PriceableAmmPool::Concentrated(
        ConcentratedPriceableAmmPool {
            address: subgraph_priceable_pool.id.0,
            token0,
            token1,
            price,
        },
    ))
}
