use alloy::hex::ToHexExt;
use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_transaction_filter::BooleanTransactionFilter;
use md5::{Digest, Md5};
use serde::Serialize;

use crate::events_source::EventsBatch;

pub mod fs;

#[derive(Serialize)]
struct CacheHashPreimage<'a> {
    starting_version: u64,
    transactions_filter: Option<&'a BooleanTransactionFilter>,
}

pub fn get_cache_hash(
    starting_version: Option<u64>,
    transactions_filter: Option<&BooleanTransactionFilter>,
) -> anyhow::Result<String> {
    let data = serde_json::to_vec(&CacheHashPreimage {
        starting_version: starting_version.unwrap_or(0),
        transactions_filter,
    })
    .context("Could not convert cache hash preimage to bytes")?;

    let mut hasher = Md5::new();
    hasher.update(&data);
    let hash = hasher.finalize();

    Ok(hash.encode_hex_with_prefix())
}

#[async_trait::async_trait]
pub trait CachedEventsSource: Send + Sync + 'static {
    fn is_empty(&self) -> bool;

    fn end_version(&self) -> anyhow::Result<u64>;

    async fn next_batch(&mut self) -> anyhow::Result<Option<EventsBatch>>;

    async fn append_batch(&mut self, batch: &EventsBatch) -> anyhow::Result<()>;
}
