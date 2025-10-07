use alloy::primitives::U256;

use super::address::Address;

#[derive(Debug, Clone, Copy)]
pub struct Distributable {
    pub asset: Option<Address>,
    pub amount: U256,
}
