use alloy::primitives::{Bytes, I256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::address::Address;

use crate::traits::tokenized_vault::TokenizedVaultUpdateEvent;

pub mod aave_v3;
pub mod amm;
pub mod bridge;
pub mod erc4626_vault;
pub mod fungible_assets;
pub mod gmx_v1;
pub mod liquity_v2;
pub mod metrom;
pub mod multisigs;
pub mod odyssey;
pub mod tokenized_vault;

#[async_trait::async_trait]
pub trait DataSource: Send + Sync + 'static {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
}

#[derive(Debug)]
pub struct Update<U> {
    pub id: Bytes,
    pub timestamp: NaiveDateTime,
    pub event: U,
}

#[derive(Debug)]
pub enum BaseUpdateEvent {
    LiquidityChange {
        position_id: Bytes,
        owner: Address,
        delta: I256,
        tokenized_vault_id: Option<Bytes>,
    },
    LiquidityTransfer {
        from: Address,
        to: Address,
        amount: U256,
    },
    TokenizedVault(TokenizedVaultUpdateEvent),
}
