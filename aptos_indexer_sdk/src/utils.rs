use alloy::primitives::U64;
use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Event;
use metrom_commons::types::address::Address;

use crate::traits::ProcessableTransaction;

pub fn native_u64_to_wrapped_u64(value: u64) -> anyhow::Result<U64> {
    let out: U64 = value.try_into().context("Could not convert u64 to U64")?;
    Ok(out)
}

pub fn get_event_id(transaction: &ProcessableTransaction, index: usize) -> Vec<u8> {
    ((transaction.version << 40) + (index as u64))
        .to_be_bytes()
        .to_vec()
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

pub fn get_normalized_address_string(address: Address) -> String {
    let as_str = address.to_string();
    let as_str = as_str.trim_start_matches("0x").trim_start_matches("0");
    format!("0x{}", if as_str.is_empty() { "0" } else { as_str })
}

pub fn get_event_signature(address: Address, type_str: &str) -> String {
    format!("{}::{}", get_normalized_address_string(address), type_str)
}

pub fn get_resource_signature(address: Address, type_str: &str) -> String {
    get_event_signature(address, type_str)
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_get_normalized_address_string() {
        let address: Address = "0x0".parse().unwrap();
        assert_eq!(
            address.to_string(),
            "0x0000000000000000000000000000000000000000000000000000000000000000"
        );
        assert_eq!(get_normalized_address_string(address), "0x0");

        let address: Address = "0x0244c176d3d3db102bc46581cd22050e371afdce03c58307507ce6eef450d166"
            .parse()
            .unwrap();
        assert_eq!(
            address.to_string(),
            "0x0244c176d3d3db102bc46581cd22050e371afdce03c58307507ce6eef450d166"
        );
        assert_eq!(
            get_normalized_address_string(address),
            "0x244c176d3d3db102bc46581cd22050e371afdce03c58307507ce6eef450d166"
        );

        let address: Address = "0x357b0b74bc833e95a115ad22604854d6b0fca151cecd94111770e5d6ffc9dc2b"
            .parse()
            .unwrap();
        assert_eq!(
            address.to_string(),
            "0x357b0b74bc833e95a115ad22604854d6b0fca151cecd94111770e5d6ffc9dc2b"
        );
        assert_eq!(
            get_normalized_address_string(address),
            "0x357b0b74bc833e95a115ad22604854d6b0fca151cecd94111770e5d6ffc9dc2b"
        );
    }
}
