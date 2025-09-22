use alloy::primitives::{Bytes, I256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::address::Address;

use crate::traits::alm::TokenizedVaultUpdateEvent;

pub mod aave_v3;
pub mod alm;
pub mod amm;
pub mod bridge;
pub mod gmx_v1;
pub mod liquity_v2;
pub mod metrom;

#[derive(Debug)]
pub struct Update<U> {
    pub id: U256,
    pub timestamp: NaiveDateTime,
    pub event: U,
}

impl<U> Update<U> {
    pub fn new(id: Bytes, timestamp: NaiveDateTime, event: U) -> anyhow::Result<Self> {
        Ok(Self {
            id: U256::try_from_be_slice(&id.0)
                .with_context(|| format!("Could not convert bytes {id} to U256"))?,
            timestamp,
            event,
        })
    }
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
