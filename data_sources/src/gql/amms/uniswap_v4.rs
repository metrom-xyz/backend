// The Metrom Uniswap v4 and Uniswap v3 subgraph schemas we use are
// identical so we just reuse the Uni v3 client internally

use std::collections::HashMap;

use alloy::primitives::U256;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address, amm::Amm, amm_pool_id::AmmPoolId, amm_pool_id_algorithm::AmmPoolIdAlgorithm,
    positions::ConcentratedAmmPoolLiquidityPositions,
};

use crate::{
    clients::gql::GqlClientError,
    gql::amms::uniswap_v3::metrom::{
        UniswapV3MetromPriceableSubgraphClient, UniswapV3MetromSubgraphClient,
    },
    traits::{
        DataSource, Update,
        amm::{
            PriceableAmmDataSource, PriceableAmmPool, PriceableToken,
            concentrated_liquidity::{
                ConcentratedAmmPoolUpdateEvent, ConcentratedLiquidityAmmPool,
                ConcentratedLiquidityProcessableAmmDataSource,
            },
            ticks::{
                ActiveTick, ActiveTickAndLiquidityInRange, ConcentratedLiquidityPoolState, Tick,
                TicksAmmDataSource,
            },
        },
        tokenized_vault::TokenizedVaultDataSource,
    },
};

pub struct UniswapV4SubgraphClient(UniswapV3MetromSubgraphClient);

impl UniswapV4SubgraphClient {
    pub fn new(
        url: String,
        tokenized_vaults: Vec<Box<dyn TokenizedVaultDataSource>>,
    ) -> Result<Self, GqlClientError> {
        Ok(Self(UniswapV3MetromSubgraphClient::new(
            url,
            tokenized_vaults,
        )?))
    }
}

#[async_trait::async_trait]
impl DataSource for UniswapV4SubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        self.0.ready(timestamp).await
    }
}

#[async_trait::async_trait]
impl ConcentratedLiquidityProcessableAmmDataSource for UniswapV4SubgraphClient {
    async fn fetch_concentrated_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityAmmPool> {
        self.0
            .fetch_concentrated_pool_at_block(block_number, pool_id)
            .await
    }

    async fn fetch_concentrated_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
        self.0
            .fetch_concentrated_positions_at_block(block_number, pool_id)
            .await
    }

    fn supports_fetch_concentrated_updates_in_range(&self) -> bool {
        false
    }

    async fn fetch_concentrated_updates_in_range(
        &self,
        _: AmmPoolId,
        _: NaiveDateTime,
        _: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>> {
        anyhow::bail!("Fetching updates in range is not supported for Uni v4")
    }
}

#[async_trait::async_trait]
impl TicksAmmDataSource for UniswapV4SubgraphClient {
    async fn fetch_pool_state_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityPoolState> {
        self.0
            .fetch_pool_state_at_block(block_number, pool_id)
            .await
    }

    async fn fetch_pool_active_tick(&self, pool_id: AmmPoolId) -> anyhow::Result<ActiveTick> {
        self.0.fetch_pool_active_tick(pool_id).await
    }

    async fn fetch_pool_ticks_in_range(
        &self,
        pool_id: AmmPoolId,
        lower_idx: i32,
        upper_idx: i32,
    ) -> anyhow::Result<Vec<Tick>> {
        self.0
            .fetch_pool_ticks_in_range(pool_id, lower_idx, upper_idx)
            .await
    }

    async fn fetch_active_tick_and_liquidity_in_range(
        &self,
        pool_id: AmmPoolId,
        lower_idx: i32,
        upper_idx: i32,
    ) -> anyhow::Result<ActiveTickAndLiquidityInRange> {
        self.0
            .fetch_active_tick_and_liquidity_in_range(pool_id, lower_idx, upper_idx)
            .await
    }
}

pub struct UniswapV4PriceableSubgraphClient(UniswapV3MetromPriceableSubgraphClient);

impl UniswapV4PriceableSubgraphClient {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        dex: String,
        url: String,
        supports_get_all_pools_with_tvl: bool,
        pool_id_algorithm: Option<AmmPoolIdAlgorithm>,
        fee_unit: Option<u32>,
    ) -> Result<Self, GqlClientError> {
        Ok(Self(UniswapV3MetromPriceableSubgraphClient::new(
            dex,
            url,
            supports_get_all_pools_with_tvl,
            pool_id_algorithm,
            fee_unit,
        )?))
    }
}

#[async_trait::async_trait]
impl DataSource for UniswapV4PriceableSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        self.0.ready(timestamp).await
    }
}

#[async_trait::async_trait]
impl PriceableAmmDataSource for UniswapV4PriceableSubgraphClient {
    fn supports_get_all_pools_with_tvl(&self) -> bool {
        self.0.supports_get_all_pools_with_tvl()
    }

    async fn fetch_priceable_pools_by_ids(
        &self,
        ids: Vec<AmmPoolId>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        Ok(update_amm_for_priceable_pools(
            self.0.fetch_priceable_pools_by_ids(ids).await?,
        ))
    }

    async fn fetch_priceable_pools_by_tokens(
        &self,
        base_token_addresses: Vec<Address>,
        quote_token_addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        Ok(update_amm_for_priceable_pools(
            self.0
                .fetch_priceable_pools_by_tokens(base_token_addresses, quote_token_addresses)
                .await?,
        ))
    }

    async fn fetch_priceable_pools_containing_tokens(
        &self,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        Ok(update_amm_for_priceable_pools(
            self.0
                .fetch_priceable_pools_containing_tokens(addresses)
                .await?,
        ))
    }

    async fn fetch_active_liquidity_by_addresses(
        &self,
        pool_id: AmmPoolId,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<Address, U256>> {
        self.0
            .fetch_active_liquidity_by_addresses(pool_id, addresses)
            .await
    }
}

fn update_amm_for_priceable_pools(
    mut pools: HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>,
) -> HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>> {
    for (_, pool) in pools.iter_mut() {
        pool.amm = Amm::UniswapV4;
    }
    pools
}

// #[cfg(test)]
// mod test {
//     use alloy::primitives::address;

//     use super::*;

//     #[tokio::test]
//     async fn test_uniswap_v4_fetch_priceable_pools() {
//         let client = UniswapV4PriceableSubgraphClient::new(
//             "uniswap-v4".into(),
//             "https://api.studio.thegraph.com/query/68570/metrom-uni-v-4-sepolia/0.0.28".into(),
//             true,
//             None,
//             Some(1_000_000),
//         )
//         .unwrap();

//         let pools = client
//             .fetch_priceable_pools_containing_tokens(vec![
//                 address!("0xeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee").into(),
//                 address!("0x7b79995e5f793a07bc00c21412e50ecae098e7f9").into(),
//             ])
//             .await
//             .unwrap();

//         assert!(!pools.is_empty());

//         println!("Pools amount: {}", pools.len());

//         let pools: Vec<PriceableAmmPool<PriceableToken>> = pools.into_values().collect();
//         println!("First pool: {:?}", pools.first().unwrap());
//     }
// }
