use std::{collections::HashMap, time::Duration};

use alloy::{
    hex::ToHexExt,
    primitives::{aliases::U24, keccak256, Address, U256},
    sol_types::{
        sol_data::{Address as SolAddress, Uint as SolUint},
        SolType,
    },
};
use cynic::{QueryBuilder, QueryFragment, QueryVariables};

use crate::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{
        amms::{
            sorted_unique_addresses_combinations, AmmSubgraphClient, PriceableAmmPool,
            PriceableAmmSubgraphClient, PriceableToken,
        },
        croc_amm_subgraph_schema as schema, SerdeAddress, SerdeAmmPoolId, SerdeF64, SerdeU256,
    },
    types::{amm::Amm, amm_pool_id::AmmPoolId, amm_pool_id_algorithm::AmmPoolIdAlgorithm},
    utils::humanize_u256,
};

// shared query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "croc-amm-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: SerdeAddress,
    pub decimals: SerdeU256,
    pub symbol: String,
    pub name: String,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "croc-amm-subgraph", graphql_type = "Pool")]
struct SubgraphPriceableAmmPool {
    id: SerdeAddress,
    token0: SubgraphToken,
    token1: SubgraphToken,
    token0_tvl: SerdeU256,
    token1_tvl: SerdeU256,
    price: SerdeF64,
    fee: i32,
}

// priceable pools by addresses query structs

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsByAddressesQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
    addresses: Option<Vec<SerdeAmmPoolId>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "croc-amm-subgraph",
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
    schema = "croc-amm-subgraph",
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
            id_gt: $last_token1_pools_id,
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
    schema = "croc-amm-subgraph",
    graphql_type = "Query",
    variables = "PriceableAmmPoolsContainingTokensQueryVariables"
)]
struct PriceableAmmPoolsContainingTokensQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_token0_pool_id, concentratedLiquidity_gt: $liquidity_gt, token0_in: $addresses }
    )]
    #[cynic(rename = "pools")]
    token0_pools: Vec<SubgraphPriceableAmmPool>,
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_token1_pool_id, concentratedLiquidity_gt: $liquidity_gt, token1_in: $addresses }
    )]
    #[cynic(rename = "pools")]
    token1_pools: Vec<SubgraphPriceableAmmPool>,
}

pub struct CrocPricingSubgraphClient {
    dex: String,
    supports_get_all_pools_with_tvl: bool,
    pool_id_algorithm: Option<AmmPoolIdAlgorithm>,
    fee_unit: Option<u32>,
    client: SubgraphClient,
    page_size: usize,
}

impl CrocPricingSubgraphClient {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        dex: String,
        supports_get_all_pools_with_tvl: bool,
        pool_id_algorithm: Option<AmmPoolIdAlgorithm>,
        fee_unit: Option<u32>,
        url: String,
        timeout: Duration,
        max_rps: u32,
        page_size: usize,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            dex,
            supports_get_all_pools_with_tvl,
            pool_id_algorithm,
            fee_unit,
            client: SubgraphClient::new(url, timeout, max_rps)?,
            page_size,
        })
    }
}

impl AmmSubgraphClient for CrocPricingSubgraphClient {
    fn dex(&self) -> String {
        self.dex.clone()
    }
}

#[async_trait::async_trait]
impl PriceableAmmSubgraphClient for CrocPricingSubgraphClient {
    fn supports_get_all_pools_with_tvl(&self) -> bool {
        self.supports_get_all_pools_with_tvl
    }

    async fn fetch_priceable_pools_by_ids(
        &self,
        ids: Vec<AmmPoolId>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }

        let mut pools = HashMap::new();
        let mut last_id = Address::ZERO;

        let ids: Vec<SerdeAmmPoolId> = ids.into_iter().map(|id| id.into()).collect();
        loop {
            let subgraph_pools = self
                .client
                .query(PriceableAmmPoolsByAddressesQuery::build(
                    PriceableAmmPoolsByAddressesQueryVariables {
                        page_size: Some(self.page_size as i32),
                        last_id: Some(SerdeAddress(last_id)),
                        addresses: Some(ids.clone()),
                    },
                ))
                .await?
                .pools;

            last_id = if subgraph_pools.len() < self.page_size {
                Address::ZERO
            } else {
                subgraph_pools.last().unwrap().id.0
            };

            for pool in subgraph_pools.into_iter() {
                pools.insert(
                    AmmPoolId::Address(pool.id.0),
                    convert_priceable_amm_pool(pool, self.dex.clone(), self.fee_unit)?,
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
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        if base_token_addresses.is_empty() || quote_token_addresses.is_empty() {
            return Ok(HashMap::new());
        }

        if let Some(ref pool_id_algorithm) = self.pool_id_algorithm {
            let address_combinations =
                sorted_unique_addresses_combinations(base_token_addresses, quote_token_addresses);

            let pool_ids = match pool_id_algorithm {
                AmmPoolIdAlgorithm::DeterministicFeeTiersAddress {
                    deployer,
                    init_code_hash,
                    fee_tiers,
                } => {
                    let mut pool_ids = vec![];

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
                            pool_ids.push(AmmPoolId::Address(computed_address));
                        }
                    }

                    pool_ids
                }
                AmmPoolIdAlgorithm::DynamicFeeAddress {
                    deployer,
                    init_code_hash,
                } => {
                    type Salt = (SolAddress, SolAddress);

                    address_combinations
                        .into_iter()
                        .map(|(address0, address1)| {
                            AmmPoolId::Address(deployer.create2(
                                keccak256(Salt::abi_encode(&(address0, address1))),
                                init_code_hash,
                            ))
                        })
                        .collect()
                }
            };

            return self.fetch_priceable_pools_by_ids(pool_ids).await;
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
                        page_size: Some(self.page_size as i32),
                        last_token0_pools_id: Some(SerdeAddress(last_token0_pools_id)),
                        last_token1_pools_id: Some(SerdeAddress(last_token1_pools_id)),
                        base_token_addresses: Some(base_token_addresses.clone()),
                        quote_token_addresses: Some(quote_token_addresses.clone()),
                    },
                ))
                .await?;

            if let Some(last) = response.token0_pools.last() {
                last_token0_pools_id = last.id.0;
            }
            if let Some(last) = response.token1_pools.last() {
                last_token1_pools_id = last.id.0;
            }

            let should_break = response.token0_pools.len() < self.page_size
                && response.token1_pools.len() < self.page_size;

            let mut pools = response.token0_pools;
            pools.extend(response.token1_pools);

            for pool in pools.into_iter() {
                priceable_pools.insert(
                    AmmPoolId::Address(pool.id.0),
                    convert_priceable_amm_pool(pool, self.dex.clone(), self.fee_unit)?,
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
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        if !self.supports_get_all_pools_with_tvl {
            Err(anyhow::anyhow!(
                "Fetching all pools with TVLs is not supported"
            ))?;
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
                        page_size: Some(self.page_size as i32),
                        last_token0_pool_id: Some(SerdeAddress(last_token0_pool_id)),
                        last_token1_pool_id: Some(SerdeAddress(last_token1_pool_id)),
                        liquidity_gt: Some(SerdeU256(U256::ZERO)),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await?;

            if let Some(last) = response.token0_pools.last() {
                last_token0_pool_id = last.id.0;
            }
            if let Some(last) = response.token1_pools.last() {
                last_token1_pool_id = last.id.0;
            }

            let should_break = response.token0_pools.len() < self.page_size
                && response.token1_pools.len() < self.page_size;

            let mut pools = response.token0_pools;
            pools.extend(response.token1_pools);

            for pool in pools.into_iter() {
                priceable_pools.insert(
                    AmmPoolId::Address(pool.id.0),
                    convert_priceable_amm_pool(pool, self.dex.clone(), self.fee_unit)?,
                );
            }

            if should_break {
                break;
            }
        }

        Ok(priceable_pools)
    }
}

fn convert_subgraph_token(
    token: SubgraphToken,
    tvl: U256,
    token0_price: f64,
) -> Result<PriceableToken, anyhow::Error> {
    let decimals: i32 = token.decimals.0.try_into()?;

    Ok(PriceableToken {
        address: token.id.0,
        decimals,
        name: token.name,
        symbol: token.symbol,
        tvl: humanize_u256(tvl, decimals as u8)?,
        token0_price,
    })
}

fn convert_priceable_amm_pool(
    pool: SubgraphPriceableAmmPool,
    dex: String,
    fee_unit: Option<u32>,
) -> Result<PriceableAmmPool<PriceableToken>, anyhow::Error> {
    Ok(PriceableAmmPool {
        dex,
        amm: Amm::Croc,
        id: AmmPoolId::Address(pool.id.0),
        tokens: vec![
            convert_subgraph_token(pool.token0, pool.token0_tvl.0, 1.0)?,
            // notice the price is inverted here because it represents the amount of token
            // 1 required to get 1 unit of token 0. We actually want the opposite, so we invert
            convert_subgraph_token(pool.token1, pool.token1_tvl.0, 1.0 / pool.price.0)?,
        ],
        fee: if let Some(fee_unit) = fee_unit {
            Some(pool.fee as f64 / fee_unit as f64 * 100.0)
        } else {
            None
        },
    })
}
