use alloy::primitives::{U256, ruint};

pub const RAY: U256 = ruint::uint!(1_000_000_000_000_000_000_000_000_000_U256);

pub fn unscale_amount(amount: U256, index: U256) -> U256 {
    amount * RAY / index
}
