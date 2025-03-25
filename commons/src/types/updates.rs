use alloy::primitives::{Address, Bytes, I256, U256};
use chrono::NaiveDateTime;

#[derive(Debug)]
pub struct Update<E> {
    pub timestamp: NaiveDateTime,
    pub event: E,
}

#[derive(Debug)]
pub enum ConcentratedAmmPoolUpdateEvent {
    LiquidityChange {
        position_id: Bytes,
        owner: Address,
        lower_tick: i32,
        upper_tick: i32,
        direct: bool,
        delta: I256,
    },
    LiquidityTransfer {
        position_id: Bytes,
        to: Address,
    },
    TickChange(i32),
}

#[derive(Debug)]
pub enum FullRangeAmmPoolUpdateEvent {
    LiquidityChange {
        owner: Address,
        delta: I256,
    },
    LiquidityTransfer {
        from: Address,
        to: Address,
        amount: U256,
    },
}

#[derive(Debug)]
pub enum LiquityV2MintedDebtUpdateEvent {
    DebtChange {
        position_id: Bytes,
        owner: Address,
        delta: I256,
    },
    TroveTransfer {
        position_id: Bytes,
        to: Address,
    },
}

#[derive(Debug)]
pub struct LiquityV2StabilityPoolUpdateEvent {
    pub position_id: Bytes,
    pub owner: Address,
    pub delta: I256,
}
