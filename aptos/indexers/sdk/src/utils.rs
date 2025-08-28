use alloy::primitives::U64;
use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Event;
use metrom_commons::types::address::Address;

use crate::types::ProcessableTransaction;

pub fn native_u64_to_wrapped_u64(value: u64) -> anyhow::Result<U64> {
    let out: U64 = value.try_into().context("Could not convert u64 to U64")?;
    Ok(out)
}

pub fn get_event_id(transaction: &ProcessableTransaction, index: usize) -> Vec<u8> {
    let combined: u128 = ((transaction.version as u128) << 40) + (index as u128);
    let mut out = combined.to_be_bytes().to_vec();
    out.reverse();
    out
}

pub fn get_event_address(event: &Event) -> anyhow::Result<Address> {
    event
        .type_str
        .split("::")
        .next()
        .context("Could not extract contract address from event type string")?
        .parse()
        .context("Could not parse contract address")
}
