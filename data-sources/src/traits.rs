use alloy::primitives::{Bytes, I256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::address::Address;

pub mod aave_v3;
pub mod alm;
pub mod amm;
pub mod gmx_v1;
pub mod liquity_v2;
pub mod metrom;

#[derive(Debug)]
pub struct Update<E> {
    pub timestamp: NaiveDateTime,
    pub event: E,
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
    TokenizedVaultLiquidityChange {
        vault_id: Bytes,
        owner: Address,
        delta: I256,
    },
    TokenizedVaultLiquidityTransfer {
        vault_id: Bytes,
        owner: Address,
        to: Address,
        amount: U256,
    },
}
