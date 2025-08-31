use alloy::primitives::{B256, U256, keccak256};
use metrom_commons::{constants::U256_AAVE_V3_RAY, types::address::Address};

pub fn normalize_amount(amount: U256, index: U256) -> U256 {
    amount * U256_AAVE_V3_RAY / index
}

pub fn get_position_id(token: Address, debt: bool, account: Address) -> B256 {
    let mut bytes = token.as_slice().to_vec();
    bytes.push(debt as u8);
    bytes.extend(account.as_slice().into_iter());
    keccak256(bytes)
}
