use std::{collections::HashMap, net::IpAddr};

use metrom_commons::types::Address;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SubgraphsConfig {
    pub metrom: String,
    pub amms: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct ApiConfig {
    pub host: IpAddr,
    pub port: u16,
    pub chain: String,
    pub subgraphs: SubgraphsConfig,
    pub token_defillama_ids: HashMap<Address, String>,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub api: ApiConfig,
}
