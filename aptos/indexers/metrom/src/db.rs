pub mod campaigns;
pub mod claims;
pub mod distribute_rewards;
pub mod metroms;
pub mod tokens;
pub mod transactions;
pub mod whitelisted_tokens;

use std::{sync::Arc, time::Duration};

use alloy::primitives::U64;
use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Transaction;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::db;

const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct Db {
    chain_id: i32,
    chain_adapter_client: Arc<ChainAdapterClient>,
    pool: deadpool_postgres::Pool,
}

impl Db {
    pub async fn connect(
        chain_id: u64,
        chain_adapter_url: String,
        connection_string: String,
        ca_certificate_path: Option<String>,
        pool_size: usize,
    ) -> anyhow::Result<Self> {
        let chain_id = chain_id as i32;
        Ok(Self {
            chain_id,
            chain_adapter_client: ChainAdapterClient::new(
                chain_id,
                chain_adapter_url,
                CHAIN_ADAPTER_TIMEOUT,
            )
            .map(Arc::new)
            .context("Could not instantiate chain adapter client")?,
            pool: db::connect(connection_string, ca_certificate_path, pool_size)
                .await
                .context("Could not connect to the database")?,
        })
    }
}

fn native_u64_to_wrapped_u64(value: u64) -> anyhow::Result<U64> {
    let out: U64 = value.try_into().context("Could not convert u64 to U64")?;
    Ok(out)
}

fn get_event_id(transaction: &Transaction, index: usize) -> Vec<u8> {
    let combined: u128 = ((transaction.version as u128) << 40) + (index as u128);
    let mut out = combined.to_be_bytes().to_vec();
    out.reverse();
    out
}
