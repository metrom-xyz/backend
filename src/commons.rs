use std::{collections::HashMap, net::Ipv4Addr, time::Duration};

use serde::{Deserialize, Serialize};

pub const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
pub const SUBGRAPH_MAX_RPS: u32 = 3;
pub const SUBGRAPH_PAGE_SIZE: i64 = 100;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubgraphsConfig {
    pub blocks: String,
    pub metrom: String,
    pub amms: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChainConfig {
    pub update_interval_seconds: u32,
    pub epoch_interval_updates: u32,
    pub reorg_offset: u8,
    pub subgraphs: SubgraphsConfig,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ApiConfig {
    pub host: Ipv4Addr,
    pub port: u16,
}

impl Default for ApiConfig {
    fn default() -> Self {
        Self {
            host: Ipv4Addr::new(127, 0, 0, 1),
            port: 8080,
        }
    }
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Config {
    pub db_connection_string: String,
    pub cdn_endpoint: String,
    pub api: ApiConfig,
    pub chain_configs: HashMap<u32, ChainConfig>,
}
