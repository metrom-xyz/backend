use alloy::primitives::{
    Bytes, I256, U256,
    bytes::{BufMut, BytesMut},
    utils::{format_units, parse_units},
};
use anyhow::Context;

use crate::traits::Update;

macro_rules! impl_humanize_amount {
    ($name:ident, $type:ty) => {
        pub fn $name(amount: $type, decimals: u8) -> anyhow::Result<f64> {
            Ok(format_units(amount, decimals)?.parse::<f64>()?)
        }
    };
}

impl_humanize_amount!(humanize_u256, U256);
impl_humanize_amount!(humanize_i256, I256);

macro_rules! impl_dehumanize_amount {
    ($name:ident, $type:ty) => {
        pub fn $name(amount: f64, decimals: u8) -> anyhow::Result<$type> {
            Ok(parse_units(&amount.to_string(), decimals)?.into())
        }
    };
}

impl_dehumanize_amount!(dehumanize_u256, U256);
impl_dehumanize_amount!(dehumanize_i256, I256);

pub fn sort_updates_by_id_asc<U>(mut updates: Vec<Update<U>>) -> anyhow::Result<Vec<Update<U>>> {
    // Validate all id decodings first (no allocation)
    for update in &updates {
        decompose_event_id(&update.id)
            .context("Found an invalid id format while sorting updates")?;
    }

    updates.sort_by(|a, b| {
        let (ab, al) = decompose_event_id(&a.id).unwrap();
        let (bb, bl) = decompose_event_id(&b.id).unwrap();

        ab.cmp(&bb).then(al.cmp(&bl))
    });

    Ok(updates)
}

pub fn decompose_event_id(id: &Bytes) -> anyhow::Result<(U256, U256)> {
    let len = id.len();

    if len < 5 {
        anyhow::bail!("Could not decompose event id {id}");
    }

    // Last 5 bytes = log index (40 bits)
    let log_index_bytes = &id[len - 5..];
    let log_index = U256::from_be_slice(log_index_bytes);

    // Remaining bytes = block number
    let block_number_bytes = &id[..len - 5];
    let block_number = if block_number_bytes.is_empty() {
        U256::ZERO
    } else {
        U256::from_be_slice(block_number_bytes)
    };

    Ok((block_number, log_index))
}

pub fn encode_carbon_order_id(strategy_id: Bytes, order_index: u8) -> Bytes {
    let mut id = BytesMut::from(&strategy_id[..]);
    id.put_u8(order_index);
    Bytes(id.freeze())
}

#[cfg(test)]
mod test {
    use chrono::DateTime;

    use super::*;

    #[test]
    fn test_sort_updates_by_id_asc() {
        let updates = vec![
            Update {
                id: "0x5392d2000000000c".parse().unwrap(),
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: 0,
            },
            Update {
                id: "0x5396c10000000002".parse().unwrap(),
                timestamp: DateTime::from_timestamp(1, 0).unwrap().naive_utc(),
                event: 1,
            },
            Update {
                id: "0x0083adc80000000003".parse().unwrap(),
                timestamp: DateTime::from_timestamp(3, 0).unwrap().naive_utc(),
                event: 3,
            },
            Update {
                id: "0x0083adc80000000002".parse().unwrap(),
                timestamp: DateTime::from_timestamp(2, 0).unwrap().naive_utc(),
                event: 2,
            },
        ];
        let sorted = sort_updates_by_id_asc(updates).unwrap();
        let mut sorted = sorted.into_iter();
        assert_eq!(sorted.next().unwrap().event, 0);
        assert_eq!(sorted.next().unwrap().event, 1);
        assert_eq!(sorted.next().unwrap().event, 2);
        assert_eq!(sorted.next().unwrap().event, 3);
    }
}
