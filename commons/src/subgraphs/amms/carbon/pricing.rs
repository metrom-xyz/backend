use std::collections::HashMap;

use alloy::{
    hex::ToHexExt,
    primitives::{Address, B256, U256},
};
use cynic::{QueryBuilder, QueryFragment, QueryVariables};

use crate::{
    subgraphs::{
        amms::{PriceableAmmPool, PriceableAmmSubgraphClient, PriceableToken},
        carbon_amm_subgraph_schema as schema, SerdeAddress, SerdeAmmPoolId, SerdeB256, SerdeF64,
        SerdeU256,
    },
    types::{amm::Amm, amm_pool_id::AmmPoolId},
    utils::humanize_u256,
};

use super::CarbonPricingSubgraphClient;

// shared query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "carbon-amm-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: SerdeAddress,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "carbon-amm-subgraph", graphql_type = "Pool")]
struct SubgraphPriceableAmmPool {
    id: SerdeB256,
    token0: SubgraphToken,
    token1: SubgraphToken,
    token0_tvl: SerdeU256,
    token1_tvl: SerdeU256,
    price: SerdeF64,
}

// priceable pools by addresses query structs

#[derive(QueryVariables, Debug)]
struct PriceableAmmPoolsByAddressesQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeB256>,
    addresses: Option<Vec<SerdeAmmPoolId>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "carbon-amm-subgraph",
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
    last_token0_pools_id: Option<SerdeB256>,
    last_token1_pools_id: Option<SerdeB256>,
    base_token_addresses: Option<Vec<String>>,
    quote_token_addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "carbon-amm-subgraph",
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
    last_token0_pool_id: Option<SerdeB256>,
    last_token1_pool_id: Option<SerdeB256>,
    liquidity_gt: Option<SerdeU256>,
    addresses: Option<Vec<String>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "carbon-amm-subgraph",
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

#[async_trait::async_trait]
impl PriceableAmmSubgraphClient for CarbonPricingSubgraphClient {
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
        let mut last_id = B256::ZERO;

        let ids: Vec<SerdeAmmPoolId> = ids.into_iter().map(|id| id.into()).collect();
        loop {
            let subgraph_pools = self
                .client
                .query(PriceableAmmPoolsByAddressesQuery::build(
                    PriceableAmmPoolsByAddressesQueryVariables {
                        page_size: Some(self.page_size as i32),
                        last_id: Some(SerdeB256(last_id)),
                        addresses: Some(ids.clone()),
                    },
                ))
                .await?
                .pools;

            last_id = if subgraph_pools.len() < self.page_size {
                B256::ZERO
            } else {
                subgraph_pools.last().unwrap().id.0
            };

            for pool in subgraph_pools.into_iter() {
                pools.insert(
                    AmmPoolId::B256(pool.id.0),
                    convert_priceable_amm_pool(pool, self.dex.clone())?,
                );
            }

            if last_id == B256::ZERO {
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
        let mut last_token0_pools_id = B256::ZERO;
        let mut last_token1_pools_id = B256::ZERO;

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
                        last_token0_pools_id: Some(SerdeB256(last_token0_pools_id)),
                        last_token1_pools_id: Some(SerdeB256(last_token1_pools_id)),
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
                    AmmPoolId::B256(pool.id.0),
                    convert_priceable_amm_pool(pool, self.dex.clone())?,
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
        let mut last_token0_pool_id = B256::ZERO;
        let mut last_token1_pool_id = B256::ZERO;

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
                        last_token0_pool_id: Some(SerdeB256(last_token0_pool_id)),
                        last_token1_pool_id: Some(SerdeB256(last_token1_pool_id)),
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
                    AmmPoolId::B256(pool.id.0),
                    convert_priceable_amm_pool(pool, self.dex.clone())?,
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

fn convert_priceable_amm_pool(
    pool: SubgraphPriceableAmmPool,
    dex: String,
) -> anyhow::Result<PriceableAmmPool<PriceableToken>> {
    Ok(PriceableAmmPool {
        dex,
        amm: Amm::Carbon,
        id: AmmPoolId::B256(pool.id.0),
        tokens: vec![
            convert_subgraph_token(pool.token0, pool.token0_tvl.0, 1.0)?,
            // notice the price is inverted here because it represents the amount of token
            // 1 required to get 1 unit of token 0. We actually want the opposite, so we invert
            convert_subgraph_token(pool.token1, pool.token1_tvl.0, 1.0 / pool.price.0)?,
        ],
        // TODO: add fee here
        fee: None,
    })
}

#[cfg(test)]
mod test {
    use std::time::Duration;

    use alloy::primitives::address;

    use crate::subgraphs::amms::{carbon::CarbonPricingSubgraphClient, PriceableAmmSubgraphClient};

    #[tokio::test]
    async fn test_get() {
        let client = CarbonPricingSubgraphClient::new(
            "carbon".into(),
            "https://api.studio.thegraph.com/query/68570/metrom-carbon-sei/version/latest".into(),
            true,
            Duration::from_secs(10),
            2,
            100,
        )
        .unwrap();

        let base_tokens = vec![
            // eth
            address!("0x160345fC359604fC6e70E3c5fAcbdE5F7A9342d8"),
            // usdc
            address!("0x3894085Ef7Ff0f0aeDf52E2A2704928d1Ec074F1"),
            //sei
            address!("0xE30feDd158A2e3b13e9badaeABaFc5516e95e8C7"),
            address!("0xeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"),
        ];

        let pools = client
            .fetch_priceable_pools_containing_tokens(base_tokens)
            .await
            .unwrap();

        println!("POOLS LENGTH: {}", pools.len());

        for (_, pool) in pools {
            println!("POOL: {}", pool.id);
            for token in pool.tokens {
                println!("{} TVL: {}", token.symbol, token.tvl);
            }
            println!("");
        }
    }
}
