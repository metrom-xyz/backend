use std::{collections::HashMap, time::Duration};

use serde::Deserialize;

pub const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
pub const SUBGRAPH_MAX_RPS: u32 = 3;
pub const SUBGRAPH_PAGE_SIZE: i64 = 100;

#[derive(Debug, Clone, Deserialize)]
pub struct SubgraphsConfig {
    pub blocks: String,
    pub metrom: String,
    pub amms: HashMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChainConfig {
    pub update_schedule: String,
    pub epoch_schedule: String,
    pub reorg_offset: u32,
    pub subgraphs: SubgraphsConfig,
}

#[derive(Default, Debug, Deserialize)]
pub struct Config {
    pub db_connection_string: String,
    pub cdn_endpoint: String,
    pub chain_configs: HashMap<u32, ChainConfig>,
}
