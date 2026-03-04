use std::collections::HashMap;

use metrom_commons::types::{address::Address, amm_pool_id::AmmPoolId, chain_type::ChainType};
use metrom_data_sources::registry::{DataSourceConfig, DexDataSourceConfig};
use serde::Deserialize;

use super::campaign::CampaignTarget;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize, Clone)]
pub struct LiquidityLandConfig {
    pub endpoint: String,
    pub multiplier: f64,
}

#[derive(Deserialize)]
pub struct LiquityV2ProtocolConfig {
    #[serde(flatten)]
    pub source: DataSourceConfig,
    pub liquidity_land: Option<LiquidityLandConfig>,
}

#[derive(Deserialize)]
pub struct DataSourcesConfig {
    pub liquity_v2s: HashMap<String, LiquityV2ProtocolConfig>,
    pub dexes: HashMap<String, DexDataSourceConfig>,
    pub swaps: HashMap<AmmPoolId, DataSourceConfig>,
    pub gmx_v1s: HashMap<String, DataSourceConfig>,
    pub curves: HashMap<String, DataSourceConfig>,
    pub odysseys: HashMap<String, DataSourceConfig>,
    pub chateaus: HashMap<String, DataSourceConfig>,
}

#[derive(Deserialize)]
pub struct CampaignConfig {
    pub id: i32,
    pub brand: String,
    pub targeted_brand: String,
    pub from: i64,
    pub to: i64,
    pub target: CampaignTarget,
    pub interval_seconds: i32,
    pub multiplier: f64,
    pub blacklist: Option<Vec<Address>>,
}

#[derive(Deserialize)]
pub struct ChainConfig {
    pub data_sources: DataSourcesConfig,
    pub coingecko_ids: HashMap<String, Address>,
    pub campaigns: Vec<CampaignConfig>,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub update_schedule: String,
    pub resolver_url: String,
    pub coingecko_api_key: String,
    pub chains: HashMap<ChainType, HashMap<i32, ChainConfig>>,
}
