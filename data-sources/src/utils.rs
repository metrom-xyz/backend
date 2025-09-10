use alloy::primitives::{
    Bytes, I256, U256,
    bytes::{BufMut, BytesMut},
    utils::format_units,
};
use anyhow::Context;

#[derive(Debug)]
pub struct SortableUpdate<U> {
    pub id: U256,
    pub update: U,
}

impl<U> SortableUpdate<U> {
    pub fn new(id: Bytes, update: U) -> anyhow::Result<Self> {
        Ok(Self {
            id: U256::try_from_be_slice(&id.0)
                .with_context(|| format!("Could not convert bytes {id} to U256"))?,
            update,
        })
    }

    pub fn new_raw(id: U256, update: U) -> anyhow::Result<Self> {
        Ok(Self { id, update })
    }
}

macro_rules! impl_humanize_amount {
    ($name:ident, $type:ty) => {
        pub fn $name(amount: $type, decimals: u8) -> anyhow::Result<f64> {
            Ok(format_units(amount, decimals)?.parse::<f64>()?)
        }
    };
}

impl_humanize_amount!(humanize_u256, U256);
impl_humanize_amount!(humanize_i256, I256);

pub fn encode_carbon_order_id(strategy_id: Bytes, order_index: u8) -> Bytes {
    let mut id = BytesMut::from(&strategy_id[..]);
    id.put_u8(order_index);
    Bytes(id.freeze())
}
