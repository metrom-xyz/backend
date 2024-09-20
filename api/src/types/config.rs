use std::{collections::HashMap, net::IpAddr};

use metrom_commons::types::{BigDecimal, BigUint};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SubgraphsConfig {
    pub metrom: HashMap<BigUint, String>,
}

#[derive(Debug, Deserialize)]
pub struct ApiConfig {
    pub host: IpAddr,
    pub port: u16,
    pub stale_measurements_seconds: u64,
    pub min_tvl_usd: BigDecimal,
    pub subgraphs: SubgraphsConfig,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub api: ApiConfig,
}
