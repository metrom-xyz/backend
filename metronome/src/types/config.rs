use std::collections::HashMap;

use metrom_commons::types::{address::Address, campaign_kind::CampaignKind, chain_type::ChainType};
use metrom_data_sources::registry::{
    DataSourceConfig, DexDataSourceConfig, FungibleAssetsDataSourceConfig,
};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize)]
pub struct DataManagerConfig {
    pub endpoint: String,
    pub jwt: String,
}

#[derive(Deserialize)]
pub struct S3Config {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
}

#[derive(Deserialize)]
pub struct WhitelistedToken {
    pub address: Address,
    pub decimals: u32,
    pub minimum_update_percentage_change: f64,
    pub desired_usd_hourly_rate: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MetromContractVersion {
    Legacy,
    WithReimbursementFees,
}

#[derive(Deserialize)]
pub struct MetromContractConfig {
    pub address: Address,
    pub version: MetromContractVersion,
    pub reimbursement_fee_enabled: bool,
}

#[derive(Deserialize)]
pub struct CampaignsUpdateSchedulesConfig {
    pub base: String,
    pub overrides: Option<HashMap<CampaignKind, String>>,
}

#[derive(Deserialize)]
pub struct SchedulesConfig {
    pub measurements: String,
    pub campaigns_update: CampaignsUpdateSchedulesConfig,
    pub campaign_snapshot: String,
    pub rates_update: String,
}

#[derive(Deserialize)]
pub struct DataSourcesConfig {
    pub metrom: DataSourceConfig,
    pub dexes: HashMap<String, DexDataSourceConfig>,
    pub liquity_v2s: HashMap<String, DataSourceConfig>,
    pub gmx_v1s: HashMap<String, DataSourceConfig>,
    pub aave_v3s: HashMap<String, DataSourceConfig>,
    pub bridges: HashMap<String, DataSourceConfig>,
    pub fungible_assets: Option<FungibleAssetsDataSourceConfig>,
    pub erc4626s: HashMap<String, DataSourceConfig>,
}

#[derive(Deserialize)]
pub struct WhitelistedTokensConfig {
    pub rewards: Vec<WhitelistedToken>,
    pub fees: Vec<WhitelistedToken>,
}

#[derive(Deserialize)]
pub struct ChainConfig {
    pub name: String,
    pub schedules: SchedulesConfig,
    pub data_sources: DataSourcesConfig,
    pub whitelisted_tokens: WhitelistedTokensConfig,
}

#[derive(Deserialize)]
pub struct ChainsConfig {
    pub chain_adapter_url: String,
    pub configs: HashMap<i32, ChainConfig>,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub data_manager: DataManagerConfig,
    pub s3: S3Config,
    pub resolver_endpoint: String,
    pub chains: HashMap<ChainType, ChainsConfig>,
}
