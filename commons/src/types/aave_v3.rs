use crate::types::address::Address;

#[derive(Clone, Debug)]
pub struct AaveV3Target {
    pub brand: String,
    pub market: Address,
    pub collateral: Address,
}
