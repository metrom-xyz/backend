use std::{collections::HashMap, net::IpAddr};

use anchor_client::Cluster;
use anchor_lang::prelude::Pubkey;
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
    pub min_resubmission_time_seconds: i64,
    pub max_campaign_updates_per_transaction: usize,
    pub min_confirmations: u64,
    pub updater_private_key: String,
}

#[derive(Debug, Deserialize)]
pub struct ChainConfig {
    pub cluster: Cluster,
    pub max_rps: u32,
    pub safe_block_offset: u64,
    pub transactions_manager: TransactionsManagerConfig,
    pub metrom_address: Pubkey,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub host: IpAddr,
    pub port: u16,
    pub db: DbConfig,
    pub chains: HashMap<i32, ChainConfig>,
}
