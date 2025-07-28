// The Algebra Integral and Uniswap v3 subgraph schemas we use are
// identical so we just reuse the Uni v3 client internally

use std::{collections::HashMap, time::Duration};

use alloy::primitives::U256;
use chrono::NaiveDateTime;

use crate::{
    clients::subgraph::SubgraphClientError,
    types::{
        address::Address,
        amm::Amm,
        amm_pool_id::AmmPoolId,
        amm_pool_id_algorithm::AmmPoolIdAlgorithm,
        positions::ConcentratedAmmPoolLiquidityPositions,
        updates::{ConcentratedAmmPoolUpdateEvent, Update},
    },
};

use super::{
    ActiveTick, ActiveTickAndLiquidityInRange, AmmSubgraphClient, ConcentratedLiquidityPoolState,
    ConcentratedLiquidityProcessingAmmSubgraphClient, PriceableAmmPool, PriceableAmmSubgraphClient,
    PriceableToken, Tick, TicksAmmSubgraphClient,
    uniswap_v3::{UniswapV3PricingSubgraphClient, UniswapV3SubgraphClient},
};

pub struct AlgebraIntegralSubgraphClient(UniswapV3SubgraphClient);

impl AlgebraIntegralSubgraphClient {
    pub fn new(
        dex: String,
        url: String,
        timeout: Duration,
        max_rps: u32,
        page_size: usize,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self(UniswapV3SubgraphClient::new(
            dex, url, timeout, max_rps, page_size,
        )?))
    }
}

impl AmmSubgraphClient for AlgebraIntegralSubgraphClient {
    fn dex(&self) -> String {
        self.0.dex()
    }

    fn client(&self) -> &crate::clients::subgraph::SubgraphClient {
        self.0.client()
    }
}

#[async_trait::async_trait]
impl ConcentratedLiquidityProcessingAmmSubgraphClient for AlgebraIntegralSubgraphClient {
    async fn fetch_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
        self.0
            .fetch_initial_campaign_positions(block_number, pool_id)
            .await
    }

    async fn fetch_pool_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>> {
        self.0.fetch_pool_updates_in_range(pool_id, from, to).await
    }
}

#[async_trait::async_trait]
impl TicksAmmSubgraphClient for AlgebraIntegralSubgraphClient {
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

pub struct AlgebraIntegralPricingSubgraphClient(UniswapV3PricingSubgraphClient);

impl AlgebraIntegralPricingSubgraphClient {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        dex: String,
        url: String,
        supports_get_all_pools_with_tvl: bool,
        pool_id_algorithm: Option<AmmPoolIdAlgorithm>,
        fee_unit: Option<u32>,
        timeout: Duration,
        max_rps: u32,
        page_size: usize,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self(UniswapV3PricingSubgraphClient::new(
            dex,
            url,
            supports_get_all_pools_with_tvl,
            pool_id_algorithm,
            fee_unit,
            timeout,
            max_rps,
            page_size,
        )?))
    }
}

impl AmmSubgraphClient for AlgebraIntegralPricingSubgraphClient {
    fn dex(&self) -> String {
        self.0.dex()
    }

    fn client(&self) -> &crate::clients::subgraph::SubgraphClient {
        self.0.client()
    }
}

#[async_trait::async_trait]
impl PriceableAmmSubgraphClient for AlgebraIntegralPricingSubgraphClient {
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
        pool.amm = Amm::AlgebraIntegral;
    }
    pools
}
