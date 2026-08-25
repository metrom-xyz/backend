use alloy::primitives::Address;

#[derive(Debug, Clone, Copy)]
pub struct ConcentratedAmmPoolCore {
    pub factory: Address,
    pub token_0: Address,
    pub token_1: Address,
}
