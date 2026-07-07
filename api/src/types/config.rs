use std::net::IpAddr;

use metrom_commons::types::ByChainTypeAndId;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
    pub pool_size: usize,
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
    pub classify_protocols: String,
}

#[derive(Deserialize)]
pub struct ChainConfig {
    pub pools_minimum_usd_tvl: f64,
}

#[derive(Deserialize)]
pub struct TurtleConfig {
    pub cache_ttl_seconds: u64,
    pub additional_supported_chain_ids: Vec<i32>,
    pub supported_products: Vec<String>,
}

#[derive(Deserialize)]
pub struct YieldSeekerConfig {
    pub cache_ttl_seconds: u64,
}

#[derive(Deserialize)]
pub struct AfxConfig {
    pub cache_ttl_seconds: u64,
    pub chain_id: i32,
    pub url: String,
    pub proxy_secret: String,
}

#[derive(Deserialize)]
pub struct Config {
    pub dbs: DbConfigs,
    pub resolver_endpoint: String,
    pub api: ApiConfig,
    pub schedules: SchedulesConfig,
    pub chains: ByChainTypeAndId<ChainConfig>,
    pub turtle: Option<TurtleConfig>,
    pub yield_seeker: Option<YieldSeekerConfig>,
    pub afx: Option<AfxConfig>,
}
