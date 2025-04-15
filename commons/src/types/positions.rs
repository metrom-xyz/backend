use alloy::primitives::{Address, Bytes, U256};

#[derive(Debug)]
pub struct ConcentratedAmmPoolLiquidityPosition {
    pub id: Bytes,
    pub owner: Address,
    pub liquidity: U256,
    pub direct: bool,
    pub lower_tick: i32,
    pub upper_tick: i32,
}

#[derive(Debug)]
pub struct FullRangeAmmPoolLiquidityPosition {
    pub owner: Address,
    pub liquidity: U256,
}

#[derive(Debug)]
pub enum MixedAmmPoolLiquidityPositions {
    Concentrated(Vec<ConcentratedAmmPoolLiquidityPosition>),
    FullRange(Vec<FullRangeAmmPoolLiquidityPosition>),
}

#[derive(Debug)]
pub struct LiquityV2DebtPosition {
    pub id: Bytes,
    pub owner: Address,
    pub debt: U256,
}
