use std::sync::Arc;

use anyhow::Context;
use chrono::{DateTime, NaiveDateTime};
use metrom_commons::types::address::Address;
use serde::{Deserialize, Deserializer};
use sui_indexer_alt_framework::types::{
    effects::TransactionEffectsAPI, full_checkpoint_content::Checkpoint,
    transaction::TransactionDataAPI,
};

pub fn coin_address(type_name: &str) -> anyhow::Result<Address> {
    type_name
        .parse::<Address>()
        .with_context(|| format!("Could not parse coin type {type_name} to address"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ObjectId(pub Address);

impl<'de> Deserialize<'de> for ObjectId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let bytes = <[u8; 32]>::deserialize(deserializer)?;
        Ok(Self(Address::from(bytes)))
    }
}

pub fn checkpoint_timestamp(timestamp_ms: u64) -> anyhow::Result<NaiveDateTime> {
    Ok(DateTime::from_timestamp_millis(timestamp_ms as i64)
        .with_context(|| format!("Checkpoint timestamp {timestamp_ms} out of range"))?
        .naive_utc())
}

pub fn seconds_to_timestamp(seconds: u64) -> anyhow::Result<NaiveDateTime> {
    Ok(DateTime::from_timestamp(seconds as i64, 0)
        .with_context(|| format!("Timestamp {seconds}s out of range"))?
        .naive_utc())
}

pub struct MoveEvent {
    pub module: String,
    pub name: String,
    pub tx_digest: Vec<u8>,
    pub checkpoint_sequence_number: i64,
    pub timestamp: NaiveDateTime,
    pub sender: Vec<u8>,
    pub event_seq: i64,
    pub contents: Vec<u8>,
}

impl MoveEvent {
    pub fn decode<T: for<'de> Deserialize<'de>>(&self) -> anyhow::Result<T> {
        bcs::from_bytes(&self.contents)
            .with_context(|| format!("BCS-decode {}::{} event payload", self.module, self.name))
    }
}

pub fn iter_package_events(
    checkpoint: &Arc<Checkpoint>,
    package_id: &Address,
) -> anyhow::Result<Vec<MoveEvent>> {
    let checkpoint_sequence_number = checkpoint.summary.sequence_number as i64;
    let timestamp = checkpoint_timestamp(checkpoint.summary.timestamp_ms)?;

    let mut event_seq = 0i64;
    let mut out = Vec::new();
    for tx in &checkpoint.transactions {
        let Some(events) = &tx.events else {
            continue;
        };
        let tx_digest = tx.effects.transaction_digest().inner().to_vec();
        let sender = tx.transaction.sender().to_vec();

        for event in &events.data {
            if package_id.as_slice() == &event.type_.address.into_bytes()[..] {
                out.push(MoveEvent {
                    module: event.type_.module.as_str().to_owned(),
                    name: event.type_.name.as_str().to_owned(),
                    tx_digest: tx_digest.clone(),
                    checkpoint_sequence_number,
                    timestamp,
                    sender: sender.clone(),
                    event_seq,
                    contents: event.contents.clone(),
                });
            }
            event_seq += 1;
        }
    }
    Ok(out)
}

pub fn event_id(checkpoint_sequence_number: i64, event_seq: i64) -> Vec<u8> {
    (((checkpoint_sequence_number as u128) << 64) | (event_seq as u128))
        .to_be_bytes()
        .to_vec()
}
