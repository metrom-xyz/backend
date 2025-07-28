use crate::types::address::Address;

#[derive(Clone, Debug)]
pub struct LiquityV2Target {
    pub brand: String,
    pub collateral_address: Address,
}
