use alloy::primitives::Address;

#[derive(Clone, Debug)]
pub struct GmxV1Target {
    pub brand: String,
    pub collateral_address: Address,
}
