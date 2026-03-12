use alloy::primitives::U256;
use serde::{Deserialize, Serialize};

use super::address::Address;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Distributable {
    pub asset: Option<Address>,
    pub amount: U256,
    pub remaining: U256,
}
