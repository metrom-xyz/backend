use std::{collections::HashMap, net::IpAddr};

use metrom_commons::BigUint;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct ApiConfig {
    pub host: IpAddr,
    pub port: u16,
    pub supported_chains: HashMap<BigUint, String>,
}

#[derive(Debug, Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub api: ApiConfig,
    pub db: DbConfig,
}
