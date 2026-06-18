use std::sync::Arc;

use anyhow::{anyhow, Context};
use chrono::{DateTime, NaiveDateTime};
use metrom_commons::types::address::Address;
use serde::Deserialize;
use sui_indexer_alt_framework::types::{
    effects::TransactionEffectsAPI, full_checkpoint_content::Checkpoint,
    transaction::TransactionDataAPI,
};

pub fn coin_address(type_name: &str) -> anyhow::Result<Address> {
    type_name
        .parse::<Address>()
        .map_err(|err| anyhow!("Could not parse coin type {type_name} to address: {err}"))
}

pub fn checkpoint_timestamp(timestamp_ms: u64) -> anyhow::Result<NaiveDateTime> {
    Ok(DateTime::from_timestamp_millis(timestamp_ms as i64)
        .ok_or_else(|| anyhow!("checkpoint timestamp {timestamp_ms} out of range"))?
        .naive_utc())
}

pub fn seconds_to_timestamp(seconds: u64) -> anyhow::Result<NaiveDateTime> {
    Ok(DateTime::from_timestamp(seconds as i64, 0)
        .ok_or_else(|| anyhow!("timestamp {seconds}s out of range"))?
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

    let mut out = Vec::new();
    for tx in &checkpoint.transactions {
        let Some(events) = &tx.events else {
            continue;
        };
        let tx_digest = tx.effects.transaction_digest().inner().to_vec();
        let sender = tx.transaction.sender().to_vec();

        for (event_seq, event) in events.data.iter().enumerate() {
            if package_id.as_slice() != &event.type_.address.into_bytes()[..] {
                continue;
            }
            out.push(MoveEvent {
                module: event.type_.module.as_str().to_owned(),
                name: event.type_.name.as_str().to_owned(),
                tx_digest: tx_digest.clone(),
                checkpoint_sequence_number,
                timestamp,
                sender: sender.clone(),
                event_seq: event_seq as i64,
                contents: event.contents.clone(),
            });
        }
    }
    Ok(out)
}
