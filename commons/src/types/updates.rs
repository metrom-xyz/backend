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

#[derive(Debug, Default)]
pub struct CarbonAmmPoolLiquidityPositionOrder {
    pub lower_tick: i32,
    pub upper_tick: i32,
    pub liquidity: U256,
    pub active: bool,
}

#[derive(Debug)]
pub enum CarbonAmmPoolUpdateEvent {
    StrategyChange {
        id: Bytes,
        owner: Address,
        order0: CarbonAmmPoolLiquidityPositionOrder,
        order1: CarbonAmmPoolLiquidityPositionOrder,
    },
    StrategyTransfer {
        id: Bytes,
        to: Address,
    },
    StrategyDelete(Bytes),
    TickChange(i32),
}

#[derive(Debug)]
pub enum MixedLiquidityAmmPoolUpdateEvents {
    Concentrated(Vec<Update<ConcentratedAmmPoolUpdateEvent>>),
    FullRange(Vec<Update<FullRangeAmmPoolUpdateEvent>>),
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

#[derive(Debug)]
pub enum GmxV1UpdateEvent {
    LiquidityChange {
        position_id: Bytes,
        owner: Address,
        delta: I256,
        tokenized_vault_id: Option<Bytes>,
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
