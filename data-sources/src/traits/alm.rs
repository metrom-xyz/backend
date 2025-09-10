use std::collections::HashMap;

use alloy::primitives::{Bytes, I256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address, amm_pool_id::AmmPoolId, positions::TokenizedVaultPosition,
};

use crate::{traits::Update, utils::SortableUpdate};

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
        amount: U256,
    },
}

#[mockall::automock]
#[async_trait::async_trait]
pub trait AlmDataSource: Send + Sync + 'static {
    async fn fetch_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<HashMap<Address, TokenizedVaultPosition>>;

    async fn fetch_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<SortableUpdate<Update<TokenizedVaultUpdateEvent>>>>;
}
