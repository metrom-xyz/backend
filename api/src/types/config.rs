use std::{collections::HashMap, net::IpAddr};

use metrom_commons::types::{ByChainTypeAndId, chain_type::ChainType};
use metrom_data_sources::registry::DataSourceConfig;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize)]
pub struct DbConfigs {
    pub metronome: DbConfig,
    pub points_distributor: DbConfig,
}

#[derive(Deserialize)]
pub struct ApiConfig {
    pub host: IpAddr,
    pub port: u16,
}

#[derive(Deserialize)]
pub struct SchedulesConfig {
    pub refresh_api_data: String,
}

#[derive(Deserialize)]
pub struct ChainTypeAndId {
    pub chain_type: ChainType,
    pub chain_id: i32,
}

#[derive(Deserialize)]
pub struct TurtleConfig {
    pub cache_ttl_seconds: u64,
    pub supported_products: HashMap<String, ChainTypeAndId>,
}

#[derive(Deserialize)]
pub struct DataSourcesConfig {
    pub metrom: DataSourceConfig,
}

#[derive(Deserialize)]
pub struct ChainConfig {
    pub pools_minimum_usd_tvl: f64,
    pub data_sources: DataSourcesConfig,
}

#[derive(Deserialize)]
pub struct Config {
    pub dbs: DbConfigs,
    pub resolver_endpoint: String,
    pub api: ApiConfig,
    pub schedules: SchedulesConfig,
    pub chains: ByChainTypeAndId<ChainConfig>,
    pub turtle: Option<TurtleConfig>,
    pub projects: Vec<String>,
}
