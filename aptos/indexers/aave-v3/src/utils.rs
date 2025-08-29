use alloy::primitives::{B256, U256, keccak256, ruint};
use metrom_commons::types::address::Address;

pub const RAY: U256 = ruint::uint!(1_000_000_000_000_000_000_000_000_000_U256);

pub fn normalize_amount(amount: U256, index: U256) -> U256 {
    amount * RAY / index
}

pub fn get_position_id(token: Address, debt: bool, account: Address) -> B256 {
    let mut bytes = token.as_slice().to_vec();
    bytes.push(debt as u8);
    bytes.extend(account.as_slice().into_iter());
    keccak256(bytes)
}
