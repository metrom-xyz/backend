use alloy::primitives::{
    Bytes, I256, U256,
    bytes::{BufMut, BytesMut},
    utils::{format_units, parse_units},
};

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

pub fn sort_updates_by_id_asc<U>(mut updates: Vec<Update<U>>) -> Vec<Update<U>> {
    updates.sort_by(|a, b| a.id.cmp(&b.id));
    updates
}

pub fn encode_carbon_order_id(strategy_id: Bytes, order_index: u8) -> Bytes {
    let mut id = BytesMut::from(&strategy_id[..]);
    id.put_u8(order_index);
    Bytes(id.freeze())
}
