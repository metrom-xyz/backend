use alloy::primitives::{B256, U256, keccak256, ruint};
use metrom_commons::{constants::U256_AAVE_V3_RAY, types::address::Address};

const U256_2: U256 = ruint::uint!(2_U256);

pub fn scale_amount(amount: U256, index: U256) -> U256 {
    (amount * U256_AAVE_V3_RAY + index / U256_2) / index
}

pub fn get_position_id(token: Address, debt: bool, account: Address) -> B256 {
    let mut bytes = token.as_slice().to_vec();
    bytes.push(debt as u8);
    bytes.extend(account.as_slice().into_iter());
    keccak256(bytes)
}
