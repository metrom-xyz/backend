use alloy::primitives::{Address, Bytes, I256, U256};

#[derive(Debug)]
pub struct AmmPoolLiquidityPosition {
    pub id: Bytes,
    pub owner: Address,
    pub liquidity: U256,
    pub direct: Option<bool>,
    pub lower_tick: Option<I256>,
    pub upper_tick: Option<I256>,
}

#[derive(Debug)]
pub struct LiquityV2DebtPosition {
    pub id: Bytes,
    pub owner: Address,
    pub debt: U256,
}

#[derive(Debug)]
pub struct LiquityV2CollateralPosition {
    pub id: Bytes,
    pub owner: Address,
    pub token_address: Address,
    pub deposited: U256,
}

#[derive(Debug)]
pub enum UpdatedPositions {
    AmmPoolLiquidity(Vec<AmmPoolLiquidityPosition>),
    LiquityV2Debt(Vec<LiquityV2DebtPosition>),
    LiquityV2Collateral(Vec<LiquityV2CollateralPosition>),
    LiquityV2StabilityPool(Vec<LiquityV2DebtPosition>),
}
