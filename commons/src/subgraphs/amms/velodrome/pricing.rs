use std::collections::HashMap;

use alloy::{
    hex::ToHexExt,
    primitives::{Address, Bytes, U256},
};
use cynic::{QueryBuilder, QueryFragment, QueryVariables};

use crate::{
    subgraphs::{
        SerdeAddress, SerdeAmmPoolId, SerdeBytes, SerdeF64, SerdeU256,
        amms::{
            PriceableAmmPool, PriceableAmmSubgraphClient, PriceableToken, convert_i32_subgraph_fee,
        },
        velodrome_amm_subgraph_schema as schema,
    },
    types::{amm::Amm, amm_pool_id::AmmPoolId, amm_pool_liquidity_type::AmmPoolLiquidityType},
    utils::humanize_u256,
};

use super::VelodromePricingSubgraphClient;

// shared query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "velodrome-amm-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: SerdeAddress,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "velodrome-amm-subgraph", graphql_type = "ConcentratedPool")]
struct SubgraphPriceableConcentratedAmmPool {
    id: SerdeAddress,
    token0: SubgraphToken,
    token1: SubgraphToken,
    token0_tvl: SerdeU256,
    token1_tvl: SerdeU256,
    liquidity: SerdeU256,
    price: SerdeF64,
    fee: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "velodrome-amm-subgraph", graphql_type = "FullRangePool")]
struct SubgraphPriceableFullRangeAmmPool {
    id: SerdeAddress,
    token0: SubgraphToken,
    token1: SubgraphToken,
    token0_tvl: SerdeU256,
    token1_tvl: SerdeU256,
    liquidity: SerdeU256,
    price: SerdeF64,
    fee: i32,
}

// priceable pools by addresses query structs

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsByAddressesQueryVariables {
    page_size: Option<i32>,
    last_concentrated_id: Option<SerdeAddress>,
    last_full_range_id: Option<SerdeAddress>,
    addresses: Option<Vec<SerdeAmmPoolId>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "Query",
    variables = "PriceableAmmPoolsByAddressesQueryVariables"
)]
struct PriceableAmmPoolsByAddressesQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_concentrated_id, id_in: $addresses }
    )]
    concentrated_pools: Vec<SubgraphPriceableConcentratedAmmPool>,
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_full_range_id, id_in: $addresses }
    )]
    full_range_pools: Vec<SubgraphPriceableFullRangeAmmPool>,
}

// priceable pools by tokens query

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsByTokensQueryVariables {
    page_size: Option<i32>,
    last_concentrated_token0_pools_id: Option<SerdeAddress>,
    last_concentrated_token1_pools_id: Option<SerdeAddress>,
    last_full_range_token0_pools_id: Option<SerdeAddress>,
    last_full_range_token1_pools_id: Option<SerdeAddress>,
    base_token_addresses: Option<Vec<String>>,
    quote_token_addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "Query",
    variables = "PriceableAmmPoolsByTokensQueryVariables"
)]
struct PriceableAmmPoolsByTokensQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_concentrated_token0_pools_id,
            token0_in: $base_token_addresses,
            token1_in: $quote_token_addresses
        }
    )]
    #[cynic(rename = "concentratedPools")]
    concentrated_token0_pools: Vec<SubgraphPriceableConcentratedAmmPool>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_concentrated_token1_pools_id,
            token0_in: $quote_token_addresses,
            token1_in: $base_token_addresses
        }
    )]
    #[cynic(rename = "concentratedPools")]
    concentrated_token1_pools: Vec<SubgraphPriceableConcentratedAmmPool>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_full_range_token0_pools_id,
            token0_in: $base_token_addresses,
            token1_in: $quote_token_addresses
        }
    )]
    #[cynic(rename = "fullRangePools")]
    full_range_token0_pools: Vec<SubgraphPriceableFullRangeAmmPool>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_full_range_token1_pools_id,
            token0_in: $quote_token_addresses,
            token1_in: $base_token_addresses
        }
    )]
    #[cynic(rename = "fullRangePools")]
    full_range_token1_pools: Vec<SubgraphPriceableFullRangeAmmPool>,
}

// all priceable pools query structs

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsContainingTokensQueryVariables {
    page_size: Option<i32>,
    last_concentrated_token0_pool_id: Option<SerdeAddress>,
    last_concentrated_token1_pool_id: Option<SerdeAddress>,
    last_full_range_token0_pool_id: Option<SerdeAddress>,
    last_full_range_token1_pool_id: Option<SerdeAddress>,
    liquidity_gt: Option<SerdeU256>,
    addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "Query",
    variables = "PriceableAmmPoolsContainingTokensQueryVariables"
)]
struct PriceableAmmPoolsContainingTokensQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_concentrated_token0_pool_id,
            liquidity_gt: $liquidity_gt,
            token0_in: $addresses
        }
    )]
    #[cynic(rename = "concentratedPools")]
    concentrated_token0_pools: Vec<SubgraphPriceableConcentratedAmmPool>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_concentrated_token1_pool_id,
            liquidity_gt: $liquidity_gt,
            token1_in: $addresses
        }
    )]
    #[cynic(rename = "concentratedPools")]
    concentrated_token1_pools: Vec<SubgraphPriceableConcentratedAmmPool>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_full_range_token0_pool_id,
            liquidity_gt: $liquidity_gt,
            token0_in: $addresses
        }
    )]
    #[cynic(rename = "fullRangePools")]
    full_range_token0_pools: Vec<SubgraphPriceableFullRangeAmmPool>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_full_range_token1_pool_id,
            liquidity_gt: $liquidity_gt,
            token1_in: $addresses
        }
    )]
    #[cynic(rename = "fullRangePools")]
    full_range_token1_pools: Vec<SubgraphPriceableFullRangeAmmPool>,
}

// liquidity by owners query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "velodrome-amm-subgraph", graphql_type = "ConcentratedPool")]
pub struct WrappedPoolTick {
    pub tick: i32,
}

#[derive(QueryVariables, Debug)]
struct PoolTickQueryVariables {
    pool: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolTickQueryVariables"
)]
struct PoolTickQuery {
    #[arguments(id: $pool)]
    concentrated_pool: Option<WrappedPoolTick>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "ConcentratedPosition"
)]
pub struct SubgraphConcentratedLiquidityPosition {
    pub id: SerdeBytes,
    pub owner: SerdeAddress,
    pub liquidity: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "velodrome-amm-subgraph", graphql_type = "FullRangePosition")]
pub struct SubgraphFullRangeLiquidityPosition {
    pub owner: SerdeAddress,
    pub liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct LiquidityByOwnersQueryVariables {
    page_size: Option<i32>,
    pool: Option<String>,
    last_concentrated_id: Option<SerdeBytes>,
    last_full_range_id: Option<SerdeAddress>,
    liquidity_gt: Option<SerdeU256>,
    addresses: Option<Vec<SerdeAddress>>,
    tick: Option<i32>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "velodrome-amm-subgraph",
    graphql_type = "Query",
    variables = "LiquidityByOwnersQueryVariables"
)]
struct LiquidityByOwnersQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_concentrated_id,
            pool: $pool,
            liquidity_gt: $liquidity_gt,
            owner_in: $addresses,
            lowerTick_lte: $tick,
            upperTick_gte: $tick
        }
    )]
    concentrated_positions: Vec<SubgraphConcentratedLiquidityPosition>,
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_full_range_id, pool: $pool, liquidity_gt: $liquidity_gt, owner_in: $addresses }
    )]
    full_range_positions: Vec<SubgraphFullRangeLiquidityPosition>,
}

#[async_trait::async_trait]
impl PriceableAmmSubgraphClient for VelodromePricingSubgraphClient {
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
        let mut last_concentrated_id = Address::ZERO;
        let mut last_full_range_id = Address::ZERO;

        let ids: Vec<SerdeAmmPoolId> = ids.into_iter().map(|id| id.into()).collect();
        loop {
            let PriceableAmmPoolsByAddressesQuery {
                concentrated_pools,
                full_range_pools,
            } = self
                .client
                .query(PriceableAmmPoolsByAddressesQuery::build(
                    PriceableAmmPoolsByAddressesQueryVariables {
                        page_size: Some(self.page_size as i32),
                        last_concentrated_id: Some(SerdeAddress(last_concentrated_id)),
                        last_full_range_id: Some(SerdeAddress(last_full_range_id)),
                        addresses: Some(ids.clone()),
                    },
                ))
                .await?;

            last_concentrated_id = if concentrated_pools.len() < self.page_size {
                Address::ZERO
            } else {
                concentrated_pools.last().unwrap().id.0
            };
            last_full_range_id = if full_range_pools.len() < self.page_size {
                Address::ZERO
            } else {
                full_range_pools.last().unwrap().id.0
            };

            let should_break = concentrated_pools.len() < self.page_size
                && full_range_pools.len() < self.page_size;

            for pool in concentrated_pools.into_iter() {
                pools.insert(
                    AmmPoolId::Address(pool.id.0),
                    convert_concentrated_priceable_amm_pool(pool, self.dex.clone(), self.fee_unit)?,
                );
            }

            if should_break {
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
            return self
                .fetch_priceable_pools_by_ids(
                    pool_id_algorithm
                        .amm_pool_ids_by_tokens(base_token_addresses, quote_token_addresses)?,
                )
                .await;
        }

        let mut priceable_pools = HashMap::new();
        let mut last_concentrated_token0_pools_id = Address::ZERO;
        let mut last_concentrated_token1_pools_id = Address::ZERO;
        let mut last_full_range_token0_pools_id = Address::ZERO;
        let mut last_full_range_token1_pools_id = Address::ZERO;

        let base_token_addresses: Vec<String> = base_token_addresses
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();
        let quote_token_addresses: Vec<String> = quote_token_addresses
            .iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();
        loop {
            let PriceableAmmPoolsByTokensQuery {
                concentrated_token0_pools,
                concentrated_token1_pools,
                full_range_token0_pools,
                full_range_token1_pools,
            } = self
                .client
                .query(PriceableAmmPoolsByTokensQuery::build(
                    PriceableAmmPoolsByTokensQueryVariables {
                        page_size: Some(self.page_size as i32),
                        last_concentrated_token0_pools_id: Some(SerdeAddress(
                            last_concentrated_token0_pools_id,
                        )),
                        last_concentrated_token1_pools_id: Some(SerdeAddress(
                            last_concentrated_token1_pools_id,
                        )),
                        last_full_range_token0_pools_id: Some(SerdeAddress(
                            last_full_range_token0_pools_id,
                        )),
                        last_full_range_token1_pools_id: Some(SerdeAddress(
                            last_full_range_token1_pools_id,
                        )),
                        base_token_addresses: Some(base_token_addresses.clone()),
                        quote_token_addresses: Some(quote_token_addresses.clone()),
                    },
                ))
                .await?;

            if let Some(last) = concentrated_token0_pools.last() {
                last_concentrated_token0_pools_id = last.id.0;
            }
            if let Some(last) = concentrated_token1_pools.last() {
                last_concentrated_token1_pools_id = last.id.0;
            }
            if let Some(last) = full_range_token0_pools.last() {
                last_full_range_token0_pools_id = last.id.0;
            }
            if let Some(last) = full_range_token1_pools.last() {
                last_full_range_token1_pools_id = last.id.0;
            }

            let should_break = concentrated_token0_pools.len() < self.page_size
                && concentrated_token1_pools.len() < self.page_size
                && full_range_token0_pools.len() < self.page_size
                && full_range_token1_pools.len() < self.page_size;

            let mut concentrated_pools = concentrated_token0_pools;
            concentrated_pools.extend(concentrated_token1_pools);

            for pool in concentrated_pools.into_iter() {
                priceable_pools.insert(
                    AmmPoolId::Address(pool.id.0),
                    convert_concentrated_priceable_amm_pool(pool, self.dex.clone(), self.fee_unit)?,
                );
            }

            let mut full_range_pools = full_range_token0_pools;
            full_range_pools.extend(full_range_token1_pools);

            for pool in full_range_pools.into_iter() {
                priceable_pools.insert(
                    AmmPoolId::Address(pool.id.0),
                    convert_full_range_priceable_amm_pool(pool, self.dex.clone(), self.fee_unit)?,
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
        let mut last_concentrated_token0_pool_id = Address::ZERO;
        let mut last_concentrated_token1_pool_id = Address::ZERO;
        let mut last_full_range_token0_pool_id = Address::ZERO;
        let mut last_full_range_token1_pool_id = Address::ZERO;

        let addresses: Vec<String> = addresses
            .into_iter()
            .map(|address| address.encode_hex_with_prefix())
            .collect();
        loop {
            let PriceableAmmPoolsContainingTokensQuery {
                concentrated_token0_pools,
                concentrated_token1_pools,
                full_range_token0_pools,
                full_range_token1_pools,
            } = self
                .client
                .query(PriceableAmmPoolsContainingTokensQuery::build(
                    PriceableAmmPoolsContainingTokensQueryVariables {
                        page_size: Some(self.page_size as i32),
                        last_concentrated_token0_pool_id: Some(SerdeAddress(
                            last_concentrated_token0_pool_id,
                        )),
                        last_concentrated_token1_pool_id: Some(SerdeAddress(
                            last_concentrated_token1_pool_id,
                        )),
                        last_full_range_token0_pool_id: Some(SerdeAddress(
                            last_full_range_token0_pool_id,
                        )),
                        last_full_range_token1_pool_id: Some(SerdeAddress(
                            last_full_range_token1_pool_id,
                        )),
                        liquidity_gt: Some(SerdeU256(U256::ZERO)),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await?;

            if let Some(last) = concentrated_token0_pools.last() {
                last_concentrated_token0_pool_id = last.id.0;
            }
            if let Some(last) = concentrated_token1_pools.last() {
                last_concentrated_token1_pool_id = last.id.0;
            }
            if let Some(last) = full_range_token0_pools.last() {
                last_full_range_token0_pool_id = last.id.0;
            }
            if let Some(last) = full_range_token1_pools.last() {
                last_full_range_token1_pool_id = last.id.0;
            }

            let should_break = concentrated_token0_pools.len() < self.page_size
                && concentrated_token1_pools.len() < self.page_size
                && full_range_token0_pools.len() < self.page_size
                && full_range_token1_pools.len() < self.page_size;

            let mut concentrated_pools = concentrated_token0_pools;
            concentrated_pools.extend(concentrated_token1_pools);
            for pool in concentrated_pools.into_iter() {
                priceable_pools.insert(
                    AmmPoolId::Address(pool.id.0),
                    convert_concentrated_priceable_amm_pool(pool, self.dex.clone(), self.fee_unit)?,
                );
            }

            let mut full_range_pools = full_range_token0_pools;
            full_range_pools.extend(full_range_token1_pools);
            for pool in full_range_pools.into_iter() {
                priceable_pools.insert(
                    AmmPoolId::Address(pool.id.0),
                    convert_full_range_priceable_amm_pool(pool, self.dex.clone(), self.fee_unit)?,
                );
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

        let page_size = self.page_size / 2;

        let pool = pool_id.encode_hex_with_prefix();
        let addresses: Vec<SerdeAddress> = addresses.into_iter().map(SerdeAddress).collect();

        let mut last_concentrated_id = Bytes::new();
        let mut last_full_range_id = Address::ZERO;

        let tick = self
            .client
            .query(PoolTickQuery::build(PoolTickQueryVariables {
                pool: pool_id.encode_hex_with_prefix().into(),
            }))
            .await?
            .concentrated_pool
            .map(|pool| pool.tick);

        loop {
            let response = self
                .client
                .query(LiquidityByOwnersQuery::build(
                    LiquidityByOwnersQueryVariables {
                        page_size: Some(page_size as i32),
                        pool: Some(pool.clone()),
                        liquidity_gt: Some(U256::ZERO.into()),
                        last_concentrated_id: Some(last_concentrated_id.clone().into()),
                        last_full_range_id: Some(last_full_range_id.into()),
                        addresses: Some(addresses.clone()),
                        tick: tick.clone(),
                    },
                ))
                .await?;

            if let Some(last) = response.concentrated_positions.last() {
                last_concentrated_id = last.id.0.clone();
            }
            if let Some(last) = response.full_range_positions.last() {
                last_full_range_id = last.owner.0;
            }

            let should_break = response.concentrated_positions.len() < page_size
                && response.full_range_positions.len() < page_size;

            for position in response.concentrated_positions.into_iter() {
                *liquidity.entry(position.owner.0).or_default() += position.liquidity.0;
            }

            for position in response.full_range_positions.into_iter() {
                *liquidity.entry(position.owner.0).or_default() += position.liquidity.0;
            }

            if should_break {
                break;
            }
        }

        Ok(liquidity)
    }
}

fn convert_subgraph_token(
    token: SubgraphToken,
    tvl: U256,
    token0_price: f64,
) -> anyhow::Result<PriceableToken> {
    Ok(PriceableToken {
        address: token.id.0,
        decimals: token.decimals,
        name: token.name,
        symbol: token.symbol,
        tvl: humanize_u256(tvl, token.decimals as u8)?,
        token0_price,
    })
}

macro_rules! impl_convert_priceable_amm_pool {
    ($name:ident, $type:ty, $liquidity_type:expr) => {
        fn $name(
            pool: $type,
            dex: String,
            fee_unit: Option<u32>,
        ) -> anyhow::Result<PriceableAmmPool<PriceableToken>> {
            Ok(PriceableAmmPool {
                dex,
                amm: Amm::Velodrome,
                liquidity_type: $liquidity_type,
                liquidity: pool.liquidity.0,
                id: AmmPoolId::Address(pool.id.0),
                tokens: vec![
                    convert_subgraph_token(pool.token0, pool.token0_tvl.0, 1.0)?,
                    // notice the price is inverted here because it represents the amount of token
                    // 1 required to get 1 unit of token 0. We actually want the opposite, so we invert
                    convert_subgraph_token(pool.token1, pool.token1_tvl.0, 1.0 / pool.price.0)?,
                ],
                fee: convert_i32_subgraph_fee(pool.fee, fee_unit),
            })
        }
    };
}

impl_convert_priceable_amm_pool!(
    convert_concentrated_priceable_amm_pool,
    SubgraphPriceableConcentratedAmmPool,
    AmmPoolLiquidityType::Concentrated
);

impl_convert_priceable_amm_pool!(
    convert_full_range_priceable_amm_pool,
    SubgraphPriceableFullRangeAmmPool,
    AmmPoolLiquidityType::FullRange
);
