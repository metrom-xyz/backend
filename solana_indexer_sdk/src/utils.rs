use alloy::primitives::U64;
use anyhow::Context;

pub fn native_u64_to_wrapped_u64(value: u64) -> anyhow::Result<U64> {
    value.try_into().context("Could not convert u64 to U64")
}

/// Chronologically-sortable event/instruction id: slot (big-endian) followed by
/// the index within the slot.
pub fn get_instruction_id(slot: u64, index: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(12);
    out.extend_from_slice(&slot.to_be_bytes());
    out.extend_from_slice(&index.to_be_bytes());
    out
}
