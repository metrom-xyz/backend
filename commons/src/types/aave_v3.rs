use crate::types::address::Address;

#[derive(Clone, Debug)]
pub struct AaveV3Target {
    pub brand: String,
    pub market: Address,
    pub collateral: Address,
}

#[derive(Clone, Debug)]
pub struct AaveV3BridgeAndSupplyTarget {
    pub bridge_brand: String,
    pub aave_v3_brand: String,
    pub aave_v3_market: Address,
    pub aave_v3_collateral: Address,
}
