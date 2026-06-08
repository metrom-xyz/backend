use std::sync::Arc;

use anyhow::{Context, anyhow};
use chrono::{DateTime, NaiveDateTime};
use metrom_commons::types::address::Address;
use serde::Deserialize;
use sui_indexer_alt_framework::types::{
    effects::TransactionEffectsAPI, full_checkpoint_content::Checkpoint,
    transaction::TransactionDataAPI,
};

pub const METROM_MODULE: &str = "metrom";

pub struct MetromEvent {
    pub name: String,
    pub tx_digest: Vec<u8>,
    pub checkpoint_sequence_number: i64,
    pub timestamp: NaiveDateTime,
    pub sender: Vec<u8>,
    pub event_seq: i64,
    pub contents: Vec<u8>,
}

impl MetromEvent {
    pub fn decode<T: for<'de> Deserialize<'de>>(&self) -> anyhow::Result<T> {
        bcs::from_bytes(&self.contents)
            .with_context(|| format!("BCS-decode {} event payload", self.name))
    }
}

pub fn iter_metrom_events(
    checkpoint: &Arc<Checkpoint>,
    metrom_package_id: &Address,
) -> anyhow::Result<Vec<MetromEvent>> {
    let checkpoint_sequence_number = checkpoint.summary.sequence_number as i64;
    let timestamp = DateTime::from_timestamp_millis(checkpoint.summary.timestamp_ms as i64)
        .ok_or_else(|| anyhow!("checkpoint timestamp out of range"))?
        .naive_utc();

    let mut out = Vec::new();
    for tx in &checkpoint.transactions {
        let Some(events) = &tx.events else {
            continue;
        };
        let tx_digest = tx.effects.transaction_digest().inner().to_vec();
        let sender = tx.transaction.sender().to_vec();

        for (event_seq, event) in events.data.iter().enumerate() {
            if metrom_package_id.as_slice() != &event.type_.address.into_bytes()[..] {
                continue;
            }
            if event.type_.module.as_str() != METROM_MODULE {
                continue;
            }
            out.push(MetromEvent {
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

#[derive(Deserialize)]
pub struct CreateRewardsCampaign {
    pub id: Vec<u8>,
    pub owner: [u8; 32],
    pub from: u64,
    pub to: u64,
    pub kind: u32,
    pub data: Vec<u8>,
    pub specification_hash: Option<Vec<u8>>,
    pub reward_token: String,
    pub reward_amount: u64,
    pub reward_fee: u64,
}

#[derive(Deserialize)]
pub struct CreatePointsCampaign {
    pub id: Vec<u8>,
    pub owner: [u8; 32],
    pub from: u64,
    pub to: u64,
    pub kind: u32,
    pub data: Vec<u8>,
    pub specification_hash: Option<Vec<u8>>,
    pub points: u64,
    // Decoded to consume the BCS payload but intentionally not persisted
    pub _fee_token: String,
    pub _fee: u64,
}

#[derive(Deserialize)]
pub struct DistributeReward {
    pub campaign_id: Vec<u8>,
    pub root: Vec<u8>,
    pub data_hash: Vec<u8>,
}

#[derive(Deserialize)]
pub struct SetMinimumRewardTokenRate {
    pub token: String,
    pub minimum_rate: u64,
}

#[derive(Deserialize)]
pub struct SetMinimumFeeTokenRate {
    pub token: String,
    pub minimum_rate: u64,
}

#[derive(Deserialize)]
pub struct ClaimReward {
    pub campaign_id: Vec<u8>,
    pub token: String,
    pub amount: u64,
    pub receiver: [u8; 32],
}

#[derive(Deserialize)]
pub struct AcceptCampaignOwnership {
    pub campaign_id: Vec<u8>,
    pub owner: [u8; 32],
}

pub fn coin_address(type_name: &str) -> anyhow::Result<[u8; 32]> {
    let address = type_name
        .split("::")
        .next()
        .ok_or_else(|| anyhow!("empty coin type name"))?;
    let address = address.strip_prefix("0x").unwrap_or(address);
    let decoded = hex::decode(address).context("decode coin type address")?;
    if decoded.len() > 32 {
        anyhow::bail!("coin type address longer than 32 bytes");
    }
    let mut out = [0u8; 32];
    out[32 - decoded.len()..].copy_from_slice(&decoded);
    Ok(out)
}
