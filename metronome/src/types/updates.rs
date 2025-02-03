use alloy::primitives::{Address, Bytes, I256, U256};
use chrono::NaiveDateTime;

pub enum ConcentratedAmmPoolUpdatePayload {
    Liquidity {
        position_id: Bytes,
        owner: Address,
        lower_tick: I256,
        upper_tick: I256,
        direct: bool,
        delta: I256,
    },
    Transfer {
        position_id: Bytes,
        to: Address,
    },
    Tick(I256),
}

pub enum StableSwapAmmPoolUpdatePayload {
    Liquidity {
        owner: Address,
        delta: I256,
    },
    Transfer {
        from: Address,
        to: Address,
        amount: U256,
    },
}

pub enum AmmPoolUpdatePayload {
    Concentrated(ConcentratedAmmPoolUpdatePayload),
    StableSwap(StableSwapAmmPoolUpdatePayload),
}

pub struct AmmPoolUpdate {
    pub timestamp: NaiveDateTime,
    pub payload: AmmPoolUpdatePayload,
}

pub enum LiquityV2MintedDebtUpdatePayload {
    DebtChange { owner: Address, delta: I256 },
    TroveTransfer { to: Address },
}

pub struct LiquityV2MintedDebtUpdate {
    pub timestamp: NaiveDateTime,
    pub position_id: Bytes,
    pub payload: LiquityV2MintedDebtUpdatePayload,
}

pub enum LiquityV2CollateralUpdatePayload {
    CollateralChange {
        owner: Address,
        collateral: Address,
        delta: I256,
    },
    TroveTransfer {
        to: Address,
    },
}

pub struct LiquityV2CollateralUpdate {
    pub timestamp: NaiveDateTime,
    pub position_id: Bytes,
    pub payload: LiquityV2CollateralUpdatePayload,
}

pub struct LiquityV2StabilityPoolUpdate {
    pub timestamp: NaiveDateTime,
    pub position_id: Bytes,
    pub owner: Address,
    pub delta: I256,
}
