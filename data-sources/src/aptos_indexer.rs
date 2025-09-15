use alloy::primitives::U64;

pub mod aave_v3;
pub mod layer_zero;
pub mod metrom;

fn wrapped_u64_to_native(value: U64) -> u64 {
    value.try_into().unwrap() // should be safe to unwrap
}
