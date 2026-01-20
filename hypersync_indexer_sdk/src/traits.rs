use alloy::{
    dyn_abi::DynSolValue,
    primitives::{B256, I256, U256},
};
use anyhow::Context;
use chrono::{DateTime, NaiveDateTime};
use hypersync_client::{Decoder, simple_types::Event};
use metrom_commons::types::address::Address;

#[async_trait::async_trait]
pub trait HyperSyncIndexerDb: Clone + Send + Sync + 'static {
    type BatchDb: HyperSyncIndexerBatchDb;

    async fn get_latest_indexed_block(&self, chain_id: i32) -> anyhow::Result<Option<u64>>;

    async fn begin_indexing_batch(&self, chain_id: i32) -> anyhow::Result<Self::BatchDb>;
}

#[derive(Clone, Copy)]
pub struct Checkpoint {
    pub block_number: u64,
    pub timestamp: NaiveDateTime,
}

#[async_trait::async_trait]
pub trait HyperSyncIndexerBatchDb: Send + Sync + 'static {
    async fn update_checkpointing(&mut self, checkpoint: Checkpoint) -> anyhow::Result<()>;

    async fn delete_stale_data(&mut self, cutoff: NaiveDateTime) -> anyhow::Result<u64>;

    async fn commit(&mut self) -> anyhow::Result<()>;
}

pub struct ProcessableEvent {
    pub block_number: u64,
    pub timestamp: NaiveDateTime,
    pub tx_hash: B256,
    pub log_index: u64,
    pub address: Address,
    pub selector: B256,
    pub indexed: Vec<DynSolValue>,
    pub data: Vec<DynSolValue>,
}

impl ProcessableEvent {
    pub fn new(decoder: &Decoder, event: Event) -> anyhow::Result<Self> {
        let decoded = decoder
            .decode_log(&event.log)
            .context("Error while decoding event")?
            .context("Tried to decode unsupported event")?;

        let block = event.block.context("No block in event entity")?;

        let timestamp = block
            .timestamp
            .clone()
            .context("No timestamp in block entity")?;
        let timestamp = timestamp
            .iter()
            .try_fold(0u64, |acc, b| acc.checked_shl(8)?.checked_add(*b as u64))
            .context("Overflow while trying to convert quantity bytes to block timestamp")?;
        let timestamp = DateTime::from_timestamp(timestamp as i64, 0)
            .with_context(|| format!("Could not build DateTime from epoch {timestamp}"))?
            .naive_utc();

        let block_number: u64 = event
            .log
            .block_number
            .context("No number in event entity")?
            .into();
        let tx_hash: B256 = (&event
            .log
            .transaction_hash
            .clone()
            .context("No hash in transaction entity")?)
            .into();
        let log_index: u64 = event
            .log
            .log_index
            .context("No index in event entity")?
            .into();
        let address: Address = event
            .log
            .address
            .as_ref()
            .map(|address| address.into())
            .context("No address in event entity")?;

        let selector = decoded.selector.with_context(|| {
            format!("No selector in event at transaction hash {tx_hash}, index {log_index}")
        })?;

        Ok(Self {
            block_number,
            timestamp,
            tx_hash,
            log_index,
            address,
            selector,
            indexed: decoded.indexed,
            data: decoded.body,
        })
    }

    pub fn get_indexed_address(&self, index: usize) -> anyhow::Result<Address> {
        Ok(self
            .indexed
            .get(index)
            .with_context(|| format!("No {index} indexed data entry in event"))?
            .as_address()
            .with_context(|| format!("Could not interpret {index} indexed data entry as address"))?
            .0
            .into())
    }

    pub fn get_indexed_uint(&self, index: usize) -> anyhow::Result<U256> {
        Ok(self
            .indexed
            .get(index)
            .with_context(|| format!("No {index} indexed data entry in event"))?
            .as_uint()
            .with_context(|| format!("Could not interpret {index} indexed data entry as uint"))?
            .0)
    }

    pub fn get_indexed_int(&self, index: usize) -> anyhow::Result<I256> {
        Ok(self
            .indexed
            .get(index)
            .with_context(|| format!("No {index} indexed data entry in event"))?
            .as_int()
            .with_context(|| format!("Could not interpret {index} indexed data entry as int"))?
            .0)
    }

    pub fn get_data_address(&self, index: usize) -> anyhow::Result<Address> {
        Ok(self
            .data
            .get(index)
            .with_context(|| format!("No {index} data entry in event"))?
            .as_address()
            .with_context(|| format!("Could not interpret {index} data entry as address"))?
            .0
            .into())
    }

    pub fn get_data_uint(&self, index: usize) -> anyhow::Result<U256> {
        Ok(self
            .data
            .get(index)
            .with_context(|| format!("No {index} data entry in event"))?
            .as_uint()
            .with_context(|| format!("Could not interpret {index} data entry as uint"))?
            .0)
    }

    pub fn get_data_int(&self, index: usize) -> anyhow::Result<I256> {
        Ok(self
            .data
            .get(index)
            .with_context(|| format!("No {index} data entry in event"))?
            .as_int()
            .with_context(|| format!("Could not interpret {index} data entry as int"))?
            .0)
    }
}

#[async_trait::async_trait]
pub trait HyperSyncProcessor<D: HyperSyncIndexerBatchDb> {
    async fn get_dynamic_filtered_addresses(&mut self, db: &mut D) -> anyhow::Result<Vec<Address>>;

    async fn process(&mut self, db: &mut D, events: Vec<ProcessableEvent>) -> anyhow::Result<()>;
}
