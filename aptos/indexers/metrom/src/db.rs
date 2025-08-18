pub mod campaigns;
pub mod checkpoints;
pub mod claims;
pub mod distribute_rewards;
pub mod metroms;
pub mod tokens;
pub mod transactions;
pub mod whitelisted_tokens;

use alloy::primitives::U64;
use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::Transaction;
use metrom_commons::db;
use tracing::Instrument;

#[derive(Clone)]
pub struct Db {
    pool: deadpool_postgres::Pool,
}

impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
        pool_size: usize,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            pool: db::connect(connection_string, ca_certificate_path, pool_size)
                .in_current_span()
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
