use alloy::primitives::{B256, Bytes, I256, U256};
use chrono::NaiveDateTime;

use crate::traits::{
    DataSource, Update,
    amm::ticks::{
        ActiveTick, ActiveTickAndLiquidityInRange, ConcentratedLiquidityPoolState, Tick,
        TicksAmmDataSource,
    },
    tokenized_vault::TokenizedVaultUpdateEvent,
};

use metrom_commons::types::{
    address::Address, amm_pool_id::AmmPoolId, positions::ConcentratedAmmPoolLiquidityPositions,
};

#[derive(Debug, Clone)]
pub struct TokenAddressWithDecimals {
    pub address: Address,
    pub decimals: i32,
}

#[derive(Debug, Clone)]
pub struct ConcentratedLiquidityAmmPool {
    pub token0: TokenAddressWithDecimals,
    pub token1: TokenAddressWithDecimals,
    pub tick: i32,
    pub sqrt_price_x96: U256,
}

#[derive(Debug)]
pub enum ConcentratedAmmPoolUpdateEvent {
    LiquidityChange {
        position_id: Bytes,
        owner: Address,
        lower_tick: i32,
        upper_tick: i32,
        delta: I256,
        tokenized_vault_id: Option<Bytes>,
    },
    LiquidityTransfer {
        position_id: Bytes,
        to: Address,
    },
    SwapChange {
        tick: i32,
        sqrt_price_x96: U256,
    },
    TokenizedVault(TokenizedVaultUpdateEvent),
}

#[async_trait::async_trait]
pub trait ConcentratedLiquidityProcessableAmmDataSource: DataSource + TicksAmmDataSource {
    fn supports_jit_indexing(&self) -> bool;

    async fn pool_ready(
        &self,
        pool_id: AmmPoolId,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<bool>;

    async fn register_jit_indexing_task(
        &self,
        pool_id: AmmPoolId,
        campaign_id: B256,
        from_time: NaiveDateTime,
        to_time: NaiveDateTime,
    ) -> anyhow::Result<()>;

    async fn fetch_concentrated_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityAmmPool>;

    async fn fetch_concentrated_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions>;

    fn supports_fetch_concentrated_updates_in_range(&self) -> bool;

    async fn fetch_concentrated_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>>;
}

mockall::mock! {
    pub ConcentratedLiquidityAmm {}

    #[async_trait::async_trait]
    impl ConcentratedLiquidityProcessableAmmDataSource for ConcentratedLiquidityAmm {
        fn supports_jit_indexing(&self) -> bool;

        async fn pool_ready(
            &self,
            pool_id: AmmPoolId,
            timestamp: NaiveDateTime,
        ) -> anyhow::Result<bool>;

        async fn register_jit_indexing_task(
            &self,
            pool_id: AmmPoolId,
            campaign_id: B256,
            from_time: NaiveDateTime,
            to_time: NaiveDateTime,
        ) -> anyhow::Result<()>;

        async fn fetch_concentrated_pool_at_block(
            &self,
            block_number: i64,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<ConcentratedLiquidityAmmPool>;

        async fn fetch_concentrated_positions_at_block(
            &self,
            block_number: i64,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions>;

        fn supports_fetch_concentrated_updates_in_range(&self) -> bool;

        async fn fetch_concentrated_updates_in_range(
            &self,
            pool_id: AmmPoolId,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>>;
    }

    #[async_trait::async_trait]
    impl TicksAmmDataSource for ConcentratedLiquidityAmm {
        async fn fetch_pool_state_at_block(
            &self,
            block_number: i64,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<ConcentratedLiquidityPoolState>;

        async fn fetch_pool_active_tick(&self, pool_id: AmmPoolId) -> anyhow::Result<ActiveTick>;

        async fn fetch_pool_ticks_in_range(
            &self,
            pool_id: AmmPoolId,
            lower_idx: i32,
            upper_idx: i32,
        ) -> anyhow::Result<Vec<Tick>>;

        async fn fetch_active_tick_and_liquidity_in_range(
            &self,
            pool_id: AmmPoolId,
            lower_idx: i32,
            upper_idx: i32,
        ) -> anyhow::Result<ActiveTickAndLiquidityInRange>;
    }

    #[async_trait::async_trait]
    impl DataSource for ConcentratedLiquidityAmm {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
