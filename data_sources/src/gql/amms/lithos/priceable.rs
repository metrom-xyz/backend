use alloy::{hex::ToHexExt, primitives::U256};
use anyhow::Context;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use std::collections::HashMap;

use metrom_commons::{
    types::{
        address::Address,
        amm::Amm,
        amm_pool_id::AmmPoolId,
        amm_pool_liquidity_type::AmmPoolLiquidityType,
        serde::{SerdeF64, SerdeU256},
    },
    utils::dehumanize_u256,
};

use crate::{
    gql::{
        PAGE_SIZE, amms::lithos::LithosPriceableSubgraphClient,
        lithos_amm_subgraph_schema as schema, utils::cynic_id_to_address,
    },
    traits::amm::{PriceableAmmDataSource, PriceableAmmPool, PriceableToken},
};

// shared query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "lithos-amm-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: cynic::Id,
    pub decimals: SerdeU256,
    pub symbol: String,
    pub name: String,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "lithos-amm-subgraph", graphql_type = "Pair")]
struct SubgraphPriceableAmmPair {
    id: cynic::Id,
    token0: SubgraphToken,
    token1: SubgraphToken,
    reserve0: SerdeF64,
    reserve1: SerdeF64,
    token_0_price: SerdeF64,
    total_supply: SerdeF64,
}

// priceable pairs by addresses query structs

#[derive(QueryVariables, Debug)]
struct PriceableAmmPairsByAddressesQueryVariables {
    page_size: Option<i32>,
    last_id: Option<cynic::Id>,
    addresses: Option<Vec<cynic::Id>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "lithos-amm-subgraph",
    graphql_type = "Query",
    variables = "PriceableAmmPairsByAddressesQueryVariables"
)]
struct PriceableAmmPairsByAddressesQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_id, id_in: $addresses }
    )]
    pairs: Vec<SubgraphPriceableAmmPair>,
}

// priceable pairs by tokens query

#[derive(QueryVariables, Debug)]
struct PriceableAmmPairsByTokensQueryVariables {
    page_size: Option<i32>,
    last_token0_pairs_id: Option<cynic::Id>,
    last_token1_pairs_id: Option<cynic::Id>,
    base_token_addresses: Option<Vec<String>>,
    quote_token_addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "lithos-amm-subgraph",
    graphql_type = "Query",
    variables = "PriceableAmmPairsByTokensQueryVariables"
)]
struct PriceableAmmPairsByTokensQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_token0_pairs_id,
            token0_in: $base_token_addresses,
            token1_in: $quote_token_addresses
        }
    )]
    #[cynic(rename = "pairs")]
    token0_pairs: Vec<SubgraphPriceableAmmPair>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_token1_pairs_id,
            token0_in: $quote_token_addresses,
            token1_in: $base_token_addresses
        }
    )]
    #[cynic(rename = "pairs")]
    token1_pairs: Vec<SubgraphPriceableAmmPair>,
}

// all priceable pairs query structs

#[derive(QueryVariables, Debug)]
struct PriceableAmmPairsContainingTokensQueryVariables {
    page_size: Option<i32>,
    last_token0_pair_id: Option<cynic::Id>,
    last_token1_pair_id: Option<cynic::Id>,
    liquidity_gt: Option<SerdeF64>,
    addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "lithos-amm-subgraph",
    graphql_type = "Query",
    variables = "PriceableAmmPairsContainingTokensQueryVariables"
)]
struct PriceableAmmPairsContainingTokensQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_token0_pair_id, totalSupply_gt: $liquidity_gt, token0_in: $addresses }
    )]
    #[cynic(rename = "pairs")]
    token0_pairs: Vec<SubgraphPriceableAmmPair>,
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_token1_pair_id, totalSupply_gt: $liquidity_gt, token1_in: $addresses }
    )]
    #[cynic(rename = "pairs")]
    token1_pairs: Vec<SubgraphPriceableAmmPair>,
}

// liquidity by owners query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "lithos-amm-subgraph", graphql_type = "User")]
pub struct SubgraphLiquidityPositionUser {
    pub id: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "lithos-amm-subgraph", graphql_type = "LiquidityPosition")]
pub struct SubgraphLiquidityPosition {
    pub id: cynic::Id,
    pub user: SubgraphLiquidityPositionUser,
    pub liquidity_token_balance: SerdeF64,
}

#[derive(QueryVariables, Debug)]
struct LiquidityByOwnersQueryVariables {
    page_size: Option<i32>,
    pair: Option<String>,
    last_id: Option<cynic::Id>,
    liquidity_gt: Option<SerdeF64>,
    addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "lithos-amm-subgraph",
    graphql_type = "Query",
    variables = "LiquidityByOwnersQueryVariables"
)]
struct LiquidityByOwnersQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_id, pair: $pair, liquidityTokenBalance_gt: $liquidity_gt, user_in: $addresses }
    )]
    liquidity_positions: Vec<SubgraphLiquidityPosition>,
}

#[async_trait::async_trait]
impl PriceableAmmDataSource for LithosPriceableSubgraphClient {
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
        let mut last_id: cynic::Id = "".into();

        let ids: Vec<cynic::Id> = ids
            .into_iter()
            .map(|id| id.encode_hex_with_prefix().into())
            .collect();
        loop {
            let subgraph_pools = self
                .client
                .query(PriceableAmmPairsByAddressesQuery::build(
                    PriceableAmmPairsByAddressesQueryVariables {
                        page_size: Some(PAGE_SIZE as i32),
                        last_id: Some(last_id.clone()),
                        addresses: Some(ids.clone()),
                    },
                ))
                .await?
                .pairs;

            last_id = if subgraph_pools.len() < PAGE_SIZE {
                "".into()
            } else {
                subgraph_pools.last().unwrap().id.clone()
            };

            for pool in subgraph_pools.into_iter() {
                let address: AmmPoolId =
                    pool.id.inner().parse().with_context(|| {
                        format!("Could not parse pool address {}", pool.id.inner())
                    })?;
                pools.insert(address, convert_priceable_amm_pair(pool, self.dex.clone())?);
            }

            if last_id.inner().is_empty() {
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

        let mut priceable_pools = HashMap::new();
        let mut last_token0_pairs_id: cynic::Id = "".into();
        let mut last_token1_pairs_id: cynic::Id = "".into();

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
                .query(PriceableAmmPairsByTokensQuery::build(
                    PriceableAmmPairsByTokensQueryVariables {
                        page_size: Some(PAGE_SIZE as i32),
                        last_token0_pairs_id: Some(last_token0_pairs_id.clone()),
                        last_token1_pairs_id: Some(last_token1_pairs_id.clone()),
                        base_token_addresses: Some(base_token_addresses.clone()),
                        quote_token_addresses: Some(quote_token_addresses.clone()),
                    },
                ))
                .await?;

            if let Some(last) = response.token0_pairs.last() {
                last_token0_pairs_id = last.id.clone();
            }
            if let Some(last) = response.token1_pairs.last() {
                last_token1_pairs_id = last.id.clone();
            }

            let should_break =
                response.token0_pairs.len() < PAGE_SIZE && response.token1_pairs.len() < PAGE_SIZE;

            let mut pools = response.token0_pairs;
            pools.extend(response.token1_pairs);

            for pool in pools.into_iter() {
                let address: AmmPoolId =
                    pool.id.inner().parse().with_context(|| {
                        format!("Could not parse pool address {}", pool.id.inner())
                    })?;
                priceable_pools
                    .insert(address, convert_priceable_amm_pair(pool, self.dex.clone())?);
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
        let mut last_token0_pair_id: cynic::Id = "".into();
        let mut last_token1_pair_id: cynic::Id = "".into();

        let addresses: Vec<String> = addresses
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();
        loop {
            let response = self
                .client
                .query(PriceableAmmPairsContainingTokensQuery::build(
                    PriceableAmmPairsContainingTokensQueryVariables {
                        page_size: Some(PAGE_SIZE as i32),
                        last_token0_pair_id: Some(last_token0_pair_id.clone()),
                        last_token1_pair_id: Some(last_token1_pair_id.clone()),
                        liquidity_gt: Some(SerdeF64(0.0)),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await?;

            if let Some(last) = response.token0_pairs.last() {
                last_token0_pair_id = last.id.clone();
            }
            if let Some(last) = response.token1_pairs.last() {
                last_token1_pair_id = last.id.clone();
            }

            let should_break =
                response.token0_pairs.len() < PAGE_SIZE && response.token1_pairs.len() < PAGE_SIZE;

            let mut pools = response.token0_pairs;
            pools.extend(response.token1_pairs);

            for pool in pools.into_iter() {
                let address: AmmPoolId =
                    pool.id.inner().parse().with_context(|| {
                        format!("Could not parse pool address {}", pool.id.inner())
                    })?;
                priceable_pools
                    .insert(address, convert_priceable_amm_pair(pool, self.dex.clone())?);
            }

            if should_break {
                break;
            }
        }

        Ok(priceable_pools)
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
        let addresses: Vec<String> = addresses
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();

        let mut last_id: cynic::Id = "".into();

        loop {
            let positions = self
                .client
                .query(LiquidityByOwnersQuery::build(
                    LiquidityByOwnersQueryVariables {
                        page_size: Some(PAGE_SIZE as i32),
                        pair: Some(pool.clone()),
                        liquidity_gt: Some(SerdeF64(0.0)),
                        last_id: Some(last_id.clone()),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await?
                .liquidity_positions;

            last_id = if positions.len() < PAGE_SIZE {
                "".into()
            } else {
                positions.last().unwrap().id.clone()
            };

            for position in positions.into_iter() {
                let address = cynic_id_to_address(position.user.id)?;
                *liquidity.entry(address).or_default() +=
                    dehumanize_u256(position.liquidity_token_balance.0, 18)?;
            }

            if last_id.inner().is_empty() {
                break;
            }
        }

        Ok(liquidity)
    }
}

fn convert_subgraph_token(
    token: SubgraphToken,
    tvl: f64,
    token0_price: f64,
) -> anyhow::Result<PriceableToken> {
    let address: Address = token
        .id
        .inner()
        .parse()
        .with_context(|| format!("Could not parse token address {}", token.id.inner()))?;

    let decimals: i32 = token.decimals.0.try_into().with_context(|| {
        format!(
            "Could not convert token decimals {} to i32",
            token.decimals.0
        )
    })?;

    Ok(PriceableToken {
        address,
        decimals,
        name: token.name,
        symbol: token.symbol,
        tvl,
        token0_price,
    })
}

fn convert_priceable_amm_pair(
    pair: SubgraphPriceableAmmPair,
    dex: String,
) -> anyhow::Result<PriceableAmmPool<PriceableToken>> {
    let id: AmmPoolId = pair
        .id
        .inner()
        .parse()
        .with_context(|| format!("Could not parse pair address {}", pair.id.inner()))?;

    Ok(PriceableAmmPool {
        dex,
        amm: Amm::Lithos,
        liquidity_type: AmmPoolLiquidityType::FullRange,
        liquidity: dehumanize_u256(pair.total_supply.0, 18)?,
        id,
        tokens: vec![
            convert_subgraph_token(pair.token0, pair.reserve0.0, 1.0)?,
            convert_subgraph_token(pair.token1, pair.reserve1.0, pair.token_0_price.0)?,
        ],
        fee: None,
    })
}
