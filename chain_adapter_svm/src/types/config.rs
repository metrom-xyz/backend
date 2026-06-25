use std::{collections::HashMap, net::IpAddr};

use anchor_client::Cluster;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub pool_size: usize,
    pub ca_certificate_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct TransactionsManagerConfig {
    pub refresh_schedule: String,
    pub max_campaign_updates_per_transaction: usize,
    pub min_resubmission_time_seconds: i64,
    pub updater_private_key: String,
}

#[derive(Debug, Deserialize)]
pub struct BlockSamplerConfig {
    pub sample_interval_seconds: u64,
    pub retention_seconds: u64,
}

#[derive(Debug, Deserialize)]
pub struct ChainConfig {
    pub cluster: Cluster,
    pub max_rps: u32,
    pub safe_block_offset: u64,
    pub block_sampler: BlockSamplerConfig,
    pub transactions_manager: TransactionsManagerConfig,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub host: IpAddr,
    pub port: u16,
    pub db: DbConfig,
    pub chains: HashMap<i32, ChainConfig>,
}
