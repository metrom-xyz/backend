use std::collections::HashMap;

use alloy::primitives::{Bytes, I256};
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address, amm_pool_id::AmmPoolId, positions::TokenizedVaultPosition,
};

use crate::traits::{DataSource, Update};

#[derive(Debug)]
pub enum TokenizedVaultUpdateEvent {
    LiquidityChange {
        vault_id: Bytes,
        owner: Address,
        delta: I256,
    },
    LiquidityTransfer {
        vault_id: Bytes,
        owner: Address,
        to: Address,
        amount: I256,
    },
}

#[async_trait::async_trait]
pub trait TokenizedVaultDataSource: DataSource {
    async fn fetch_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<HashMap<Bytes, Vec<TokenizedVaultPosition>>>;

    fn supports_fetch_concentrated_updates_in_range(&self) -> bool;

    async fn fetch_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<TokenizedVaultUpdateEvent>>>;
}

mockall::mock! {
    pub TokenizedVault {}

    #[async_trait::async_trait]
    impl TokenizedVaultDataSource for TokenizedVault {
        async fn fetch_positions_at_block(
            &self,
            block_number: i64,
            pool_id: AmmPoolId,
        ) -> anyhow::Result<HashMap<Bytes, Vec<TokenizedVaultPosition>>>;

        fn supports_fetch_concentrated_updates_in_range(&self) -> bool;

        async fn fetch_updates_in_range(
            &self,
            pool_id: AmmPoolId,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> anyhow::Result<Vec<Update<TokenizedVaultUpdateEvent>>>;
    }

    #[async_trait::async_trait]
    impl DataSource for TokenizedVault {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
