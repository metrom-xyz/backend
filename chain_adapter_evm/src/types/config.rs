use std::{collections::HashMap, net::IpAddr};

use alloy::primitives::Address;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub pool_size: usize,
    pub ca_certificate_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RpcConfig {
    pub urls: Vec<String>,
    pub max_rps: u32,
    pub max_batch_call_size: u64,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum TransactionType {
    Legacy,
    Eip1557,
    SagaEvm,
}

#[derive(Debug, Deserialize)]
pub struct TransactionsManagerConfig {
    pub transaction_type: TransactionType,
    pub refresh_schedule: String,
    pub min_resubmission_time_seconds: i64,
    pub max_campaign_updates_per_transaction: usize,
    pub min_confirmations: u64,
    pub updater_private_key: String,
}

#[derive(Debug, Deserialize)]
pub struct ChainConfig {
    pub rpc: RpcConfig,
    pub safe_block_offset: u64,
    pub transactions_manager: Option<TransactionsManagerConfig>,
    pub multicall3_address: Address,
    pub metrom_address: Address,
}

#[derive(Debug, Deserialize)]
pub struct CachingConfig {
    pub concentrated_amm_pools_cache_ttl_seconds: u64,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub host: IpAddr,
    pub port: u16,
    pub db: DbConfig,
    pub caching: CachingConfig,
    pub chains: HashMap<i32, ChainConfig>,
}
