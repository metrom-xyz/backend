pub mod carbon_liquidity;
pub mod concentrated_liquidity;
pub mod full_range_liquidity;
pub mod mixed_liquidity;
pub mod ticks;

use std::collections::HashMap;

use alloy::primitives::U256;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address, amm::Amm, amm_pool_id::AmmPoolId,
    amm_pool_liquidity_type::AmmPoolLiquidityType,
};

use crate::traits::{DataSource, Update};

#[derive(Debug)]
pub struct PriceableAmmPool<T> {
    pub id: AmmPoolId,
    pub dex: String,
    pub amm: Amm,
    pub liquidity_type: AmmPoolLiquidityType,
    pub liquidity: U256,
    pub tokens: Vec<T>,
    pub fee: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct PriceableToken {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub tvl: f64,
    // This is the price of the token expressed in units of
    // token0 in the pool (how much token0 is required to get
    // 1 unit of this token). This will be 1 for the token0
    // in the pool
    pub token0_price: f64,
}

#[async_trait::async_trait]
pub trait PriceableAmmDataSource: DataSource {
    fn supports_get_all_pools_with_tvl(&self) -> bool;

    async fn fetch_priceable_pools_by_ids(
        &self,
        ids: Vec<AmmPoolId>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>>;

    async fn fetch_priceable_pools_by_tokens(
        &self,
        base_token_addresses: Vec<Address>,
        quote_token_addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>>;

    async fn fetch_priceable_pools_containing_tokens(
        &self,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>>;

    async fn fetch_active_liquidity_by_addresses(
        &self,
        pool: AmmPoolId,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<Address, U256>>;
}

#[derive(Debug, Clone)]
pub struct TokenWithTvl {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub tvl: f64,
}

#[async_trait::async_trait]
pub trait BaseTokenAmmDataSource: DataSource {
    async fn fetch_priceable_pools_by_ids(
        &self,
        base_token_addresses: &[Address],
        ids: Vec<AmmPoolId>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<TokenWithTvl>>>;

    async fn fetch_active_liquidity_by_addresses(
        &self,
        pool_id: AmmPoolId,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<Address, U256>>;
}

#[derive(Debug)]
pub struct AmmPoolSwap {
    pub from: Address,
    pub token_delta: f64,
}

#[async_trait::async_trait]
pub trait SwapsAmmDataSource: DataSource {
    async fn fetch_swaps_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        token_decimals: i32,
    ) -> anyhow::Result<Vec<Update<AmmPoolSwap>>>;
}

mockall::mock! {
    pub PriceableAmm {}

    #[async_trait::async_trait]
    impl PriceableAmmDataSource for PriceableAmm {
        fn supports_get_all_pools_with_tvl(&self) -> bool;

        async fn fetch_priceable_pools_by_ids(
            &self,
            ids: Vec<AmmPoolId>,
        ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>>;

        async fn fetch_priceable_pools_by_tokens(
            &self,
            base_token_addresses: Vec<Address>,
            quote_token_addresses: Vec<Address>,
        ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>>;

        async fn fetch_priceable_pools_containing_tokens(
            &self,
            addresses: Vec<Address>,
        ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>>;

        async fn fetch_active_liquidity_by_addresses(
            &self,
            pool: AmmPoolId,
            addresses: Vec<Address>,
        ) -> anyhow::Result<HashMap<Address, U256>>;
    }

    #[async_trait::async_trait]
    impl DataSource for PriceableAmm {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}

mockall::mock! {
    pub BaseTokenAmm {}

    #[async_trait::async_trait]
    impl BaseTokenAmmDataSource for BaseTokenAmm {
        async fn fetch_priceable_pools_by_ids(
            &self,
            base_token_addresses: &[Address],
            ids: Vec<AmmPoolId>,
        ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<TokenWithTvl>>>;

        async fn fetch_active_liquidity_by_addresses(
            &self,
            pool_id: AmmPoolId,
            addresses: Vec<Address>,
        ) -> anyhow::Result<HashMap<Address, U256>>;
    }

    #[async_trait::async_trait]
    impl DataSource for BaseTokenAmm {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}

mockall::mock! {
    pub SwapsAmm {}

    #[async_trait::async_trait]
    impl SwapsAmmDataSource for SwapsAmm {
        async fn fetch_swaps_in_range(
            &self,
            from: NaiveDateTime,
            to: NaiveDateTime,
            token_decimals: i32,
        ) -> anyhow::Result<Vec<Update<AmmPoolSwap>>>;
    }

    #[async_trait::async_trait]
    impl DataSource for SwapsAmm {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
