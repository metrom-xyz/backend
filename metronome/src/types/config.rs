use serde::Deserialize;
use std::collections::HashMap;

use metrom_commons::types::{Address, BigDecimal, BigUint};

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
pub struct S3Config {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct TxManagerConfig {
    pub refresh_schedule: String,
    pub min_resubmission_time_seconds: i64,
    pub max_campaign_updates_per_tx: usize,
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
    pub minimum_update_percentage_change: BigDecimal,
    pub desired_usd_hourly_rate: BigDecimal,
}

#[derive(Debug, Deserialize, Clone)]
pub struct WhitelistedRewardsConfig {
    pub update_schedule: String,
    pub multicall_address: Address,
    pub tokens: Vec<WhitelistedRewardToken>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct MetronomeConfig {
    pub chain_id: BigUint,
    pub update_schedule: String,
    pub snapshot_schedule: String,
    pub reorg_offset: BigUint,
    pub min_position_value_usd: BigDecimal,
    pub min_update_value_usd: BigDecimal,
    pub rpc_url: String,
    pub metrom_contract_address: Address,
    pub stale_measurements_seconds: u64,
    pub tx_manager: TxManagerConfig,
    pub subgraphs: SubgraphsConfig,
    pub whitelisted_rewards: WhitelistedRewardsConfig,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub data_manager: DataManagerConfig,
    pub s3: S3Config,
    pub metronome: MetronomeConfig,
}
