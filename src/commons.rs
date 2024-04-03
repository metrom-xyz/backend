use std::{collections::HashMap, time::Duration};

use serde::Deserialize;

pub const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
pub const SUBGRAPH_MAX_RPS: u32 = 3;
pub const SUBGRAPH_PAGE_SIZE: i64 = 100;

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
pub struct S3Config {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
}

#[derive(Debug, Deserialize)]
pub struct SubgraphsConfig {
    pub blocks: String,
    pub metrom: String,
    pub amms: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct ChainConfig {
    pub update_schedule: String,
    pub epoch_schedule: String,
    pub reorg_offset: u32,
    pub subgraphs: SubgraphsConfig,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub environment: Environment,
    pub s3: S3Config,
    pub db_connection_string: String,
    pub chain_configs: HashMap<u32, ChainConfig>,
}
