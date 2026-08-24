use alloy::{
    primitives::{B256, I256, U64, aliases::I24, keccak256, ruint},
    sol_types::{
        SolType,
        sol_data::{Address as SolAddress, Int as SolInt},
    },
};
use anyhow::Context;
use metrom_commons::types::address::Address;

const I256_1_000_000: I256 = I256::from_raw(ruint::uint!(1_000_000_U256));

pub fn native_u64_to_wrapped_u64(value: u64) -> anyhow::Result<U64> {
    let out: U64 = value.try_into().context("Could not convert u64 to U64")?;
    Ok(out)
}

type PositionIdTuple = (SolAddress, SolInt<24>, SolInt<24>);

pub fn get_direct_position_id(owner: Address, lower_tick_idx: i32, upper_tick_idx: i32) -> B256 {
    let lower_tick_idx_encodable: I24 = lower_tick_idx.try_into().unwrap();
    let upper_tick_idx_encodable: I24 = upper_tick_idx.try_into().unwrap();
    let encoded = PositionIdTuple::abi_encode_packed(&(
        owner.as_b160().unwrap(),
        lower_tick_idx_encodable,
        upper_tick_idx_encodable,
    ));
    keccak256(encoded)
}

pub fn fee_adjusted_amount(amount: I256, fee: i32) -> I256 {
    // fees are taken from the input amount, so if the given amount
    // is negative (i.e. removing from pool, we just leave the
    // amount unchanged)
    if amount.is_negative() {
        amount
    } else {
        let fee: I256 = fee.try_into().unwrap();
        amount * (I256_1_000_000 - fee) / I256_1_000_000
    }
}

pub fn token_id_to_bytes(token_id: &B256) -> &[u8] {
    let leading_zeroes = token_id.iter().take_while(|&&b| b == 0).count();
    &token_id[leading_zeroes..]
}
