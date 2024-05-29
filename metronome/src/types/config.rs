use serde::Deserialize;
use std::collections::HashMap;

use metrom_commons::{Address, BigUint};

#[derive(Debug, Deserialize)]
pub enum Environment {
    #[serde(alias = "local")]
    Local,
    #[serde(alias = "development")]
    Development,
    #[serde(alias = "staging")]
    Staging,
    #[serde(alias = "production")]
    Production,
}

impl Environment {
    pub fn get_s3_prefix(&self) -> String {
        match self {
            Environment::Local => "local",
            Environment::Development => "development",
            Environment::Staging => "staging",
            Environment::Production => "production",
        }
        .to_owned()
    }
}

#[derive(Debug, Deserialize)]
pub struct DataManagerConfig {
    pub endpoint: String,
    pub jwt: String,
}

#[derive(Debug, Deserialize)]
pub struct SubgraphsConfig {
    pub blocks: String,
    pub metrom: String,
    pub amms: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ChainConfig {
    pub update_schedule: String,
    pub epoch_schedule: String,
    pub reorg_offset: BigUint,
    pub rpc_url: String,
    pub metrom_contract_address: Address,
    pub updater_private_key: String,
    pub subgraphs: SubgraphsConfig,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub data_manager: DataManagerConfig,
    pub chain_configs: HashMap<BigUint, ChainConfig>,
}
