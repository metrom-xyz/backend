use alloy::{hex::ToHexExt, primitives::U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use std::collections::HashMap;

use metrom_commons::{
    types::{
        address::Address,
        amm::Amm,
        amm_pool_id::AmmPoolId,
        amm_pool_liquidity_type::AmmPoolLiquidityType,
        serde::{SerdeAddress, SerdeAmmPoolId, SerdeU256},
    },
    utils::humanize_u256,
};

use crate::{
    GqlClient, GqlClientError, check_subgraph_ready,
    gql::{PAGE_SIZE, curve_amm_subgraph_schema as schema},
    traits::{
        DataSource,
        amm::{BaseTokenAmmDataSource, PriceableAmmPool, TokenWithTvl},
    },
};

// shared query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-amm-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: SerdeAddress,
    pub decimals: SerdeU256,
    pub symbol: String,
    pub name: String,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-amm-subgraph", graphql_type = "Pool")]
struct SubgraphPriceableAmmPool {
    id: SerdeAddress,
    tokens: Vec<SubgraphToken>,
    liquidity: SerdeU256,
    tvls: Vec<SerdeU256>,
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
    schema = "curve-amm-subgraph",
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

// liquidity by owners query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-amm-subgraph", graphql_type = "Position")]
pub struct SubgraphLiquidityPosition {
    pub owner: SerdeAddress,
    pub liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct LiquidityByOwnersQueryVariables {
    page_size: Option<i32>,
    pool: Option<String>,
    last_id: Option<SerdeAddress>,
    liquidity_gt: Option<SerdeU256>,
    addresses: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "curve-amm-subgraph",
    graphql_type = "Query",
    variables = "LiquidityByOwnersQueryVariables"
)]
struct LiquidityByOwnersQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_id, pool: $pool, liquidity_gt: $liquidity_gt, owner_in: $addresses }
    )]
    positions: Vec<SubgraphLiquidityPosition>,
}

pub struct CurveBaseTokenSubgraphClient {
    dex: String,
    client: GqlClient,
}

impl CurveBaseTokenSubgraphClient {
    pub fn new(dex: String, url: String) -> Result<Self, GqlClientError> {
        Ok(Self {
            dex,
            client: GqlClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for CurveBaseTokenSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

#[async_trait::async_trait]
impl BaseTokenAmmDataSource for CurveBaseTokenSubgraphClient {
    async fn fetch_priceable_pools_by_ids(
        &self,
        base_token_addresses: &[Address],
        ids: Vec<AmmPoolId>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<TokenWithTvl>>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }

        let mut pools = HashMap::new();
        let mut last_id = Address::ZERO_B160;
        let ids: Vec<SerdeAmmPoolId> = ids.into_iter().map(|id| id.into()).collect();

        loop {
            let subgraph_pools = self
                .client
                .query(PriceableAmmPoolsByAddressesQuery::build(
                    PriceableAmmPoolsByAddressesQueryVariables {
                        page_size: Some(PAGE_SIZE as i32),
                        last_id: Some(SerdeAddress(last_id)),
                        addresses: Some(ids.clone()),
                    },
                ))
                .await?
                .pools;

            last_id = if subgraph_pools.len() < PAGE_SIZE {
                Address::ZERO_B160
            } else {
                subgraph_pools.last().unwrap().id.0
            };

            for pool in subgraph_pools.into_iter() {
                if let Some(pool) = convert_priceable_amm_pool_containing_base_tokens(
                    pool,
                    self.dex.clone(),
                    base_token_addresses,
                )? {
                    pools.insert(pool.id, pool);
                }
            }

            if last_id == Address::ZERO_B160 {
                break;
            }
        }

        Ok(pools)
    }

    async fn fetch_active_liquidity_by_addresses(
        &self,
        pool_id: AmmPoolId,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<Address, U256>> {
        let mut liquidity = HashMap::new();

        if addresses.is_empty() {
            return Ok(liquidity);
        }

        let pool = pool_id.encode_hex_with_prefix();
        let addresses: Vec<SerdeAddress> = addresses.into_iter().map(SerdeAddress).collect();
        let mut last_id = Address::ZERO_B160;

        loop {
            let positions = self
                .client
                .query(LiquidityByOwnersQuery::build(
                    LiquidityByOwnersQueryVariables {
                        page_size: Some(PAGE_SIZE as i32),
                        pool: Some(pool.clone()),
                        liquidity_gt: Some(U256::ZERO.into()),
                        last_id: Some(last_id.into()),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await?
                .positions;

            last_id = if positions.len() < PAGE_SIZE {
                Address::ZERO_B160
            } else {
                positions.last().unwrap().owner.0
            };

            for position in positions.into_iter() {
                *liquidity.entry(position.owner.0).or_default() += position.liquidity.0;
            }

            if last_id.is_zero() {
                break;
            }
        }

        Ok(liquidity)
    }
}

fn convert_subgraph_token(token: SubgraphToken, tvl: U256) -> anyhow::Result<TokenWithTvl> {
    let decimals: i32 = token.decimals.0.try_into()?;

    Ok(TokenWithTvl {
        address: token.id.0,
        decimals,
        name: token.name,
        symbol: token.symbol,
        tvl: humanize_u256(tvl, decimals as u8)?,
    })
}

fn convert_priceable_amm_pool_containing_base_tokens(
    pool: SubgraphPriceableAmmPool,
    dex: String,
    base_tokens: &[Address],
) -> anyhow::Result<Option<PriceableAmmPool<TokenWithTvl>>> {
    let mut tokens = vec![];

    for (i, token) in pool.tokens.into_iter().enumerate() {
        if !base_tokens.contains(&token.id.0) {
            return Ok(None);
        }

        let token_id = token.id.0;

        tokens.push(
            convert_subgraph_token(
                token,
                pool.tvls
                    .get(i)
                    .with_context(|| format!("No TVL for token with address {token_id}"))?
                    .0,
            )
            .with_context(|| {
                format!("Could not convert subgraph TVL for token with address {token_id}")
            })?,
        );
    }

    Ok(Some(PriceableAmmPool {
        dex,
        amm: Amm::Curve,
        liquidity_type: AmmPoolLiquidityType::FullRange,
        liquidity: pool.liquidity.0,
        id: pool.id.0.into(),
        tokens,
        fee: None,
    }))
}
