use alloy::primitives::U64;
use anyhow::Context;

pub fn native_u64_to_wrapped_u64(value: u64) -> anyhow::Result<U64> {
    let out: U64 = value.try_into().context("Could not convert u64 to U64")?;
    Ok(out)
}

pub fn get_instruction_id(slot: u64, index: u64) -> Vec<u8> {
    ((slot << 40) + (index as u64)).to_be_bytes().to_vec()
}
