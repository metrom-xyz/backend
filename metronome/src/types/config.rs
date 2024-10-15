use alloy::primitives::Address;
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Debug, Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct DataManagerConfig {
    pub endpoint: String,
    pub jwt: String,
}

#[derive(Debug, Deserialize)]
pub struct ResolverConfig {
    pub endpoint: String,
}

#[derive(Debug, Deserialize)]
pub struct S3Config {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct TransactionsManagerConfig {
    pub force_legacy: Option<bool>,
    pub refresh_schedule: String,
    pub min_resubmission_time_seconds: i64,
    pub max_campaign_updates_per_transaction: usize,
    pub min_confirmations: u64,
    pub updater_private_key: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct SubgraphsConfig {
    pub blocks: String,
    pub metrom: String,
    pub amms: HashMap<String, String>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct WhitelistedRewardToken {
    pub address: Address,
    pub symbol: String,
    pub name: String,
    pub decimals: u32,
    pub defillama_id: String,
    pub minimum_update_percentage_change: f64,
    pub desired_usd_hourly_rate: f64,
}

#[derive(Debug, Deserialize, Clone)]
pub struct WhitelistedRewardsConfig {
    pub update_schedule: String,
    pub multicall_address: Address,
    pub tokens: Vec<WhitelistedRewardToken>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct MetronomeConfig {
    pub chain_id: i32,
    pub update_schedule: String,
    pub snapshot_schedule: String,
    pub reorg_offset: i32,
    pub minimum_usd_tvl: f64,
    pub rpc_url: String,
    pub metrom_contract_address: Address,
    pub transactions_manager: TransactionsManagerConfig,
    pub subgraphs: SubgraphsConfig,
    pub whitelisted_rewards: WhitelistedRewardsConfig,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub data_manager: DataManagerConfig,
    pub resolver: ResolverConfig,
    pub s3: S3Config,
    pub metronome: MetronomeConfig,
}
