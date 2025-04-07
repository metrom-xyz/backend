use std::{collections::HashMap, time::Duration};

use alloy::primitives::{Address, U256};
use anyhow::Context;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};

use crate::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{
        amms::{AmmSubgraphClient, BaseTokenAmmSubgraphClient, PriceableAmmPool, TokenWithTvl},
        curve_amm_subgraph_schema as schema, SerdeAddress, SerdeAmmPoolId, SerdeU256,
    },
    types::{amm::Amm, amm_pool_id::AmmPoolId},
    utils::humanize_u256,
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

pub struct CurveBaseTokenSubgraphClient {
    dex: String,
    client: SubgraphClient,
    page_size: usize,
}

impl CurveBaseTokenSubgraphClient {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        dex: String,
        url: String,
        timeout: Duration,
        max_rps: u32,
        page_size: usize,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            dex,
            client: SubgraphClient::new(url, timeout, max_rps)?,
            page_size,
        })
    }
}

impl AmmSubgraphClient for CurveBaseTokenSubgraphClient {
    fn dex(&self) -> String {
        self.dex.clone()
    }
}

#[async_trait::async_trait]
impl BaseTokenAmmSubgraphClient for CurveBaseTokenSubgraphClient {
    async fn fetch_priceable_pools_by_ids(
        &self,
        base_token_addresses: &[Address],
        ids: Vec<AmmPoolId>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<TokenWithTvl>>> {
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
                if let Some(pool) = convert_priceable_amm_pool_containing_base_tokens(
                    pool,
                    self.dex.clone(),
                    &base_token_addresses,
                )? {
                    pools.insert(pool.id, pool);
                }
            }

            if last_id == Address::ZERO {
                break;
            }
        }

        Ok(pools)
    }
}

fn convert_subgraph_token(token: SubgraphToken, tvl: U256) -> Result<TokenWithTvl, anyhow::Error> {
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
) -> Result<Option<PriceableAmmPool<TokenWithTvl>>, anyhow::Error> {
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
        id: AmmPoolId::Address(pool.id.0),
        tokens,
        fee: None,
    }))
}
