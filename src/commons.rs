use std::{collections::HashMap, net::Ipv4Addr, sync::Arc, time::Duration};

use diesel::{
    r2d2::{ConnectionManager, Pool},
    PgConnection,
};
use serde::{Deserialize, Serialize};

use crate::subgraph::blocks_client::BlocksSubgraphClient;

pub const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
pub const SUBGRAPH_MAX_RPS: u32 = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubgraphsConfig {
    pub blocks: String,
    pub amms: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChainConfig {
    pub update_interval_seconds: u64,
    pub epoch_interval_updates: u64,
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
    pub chain_configs: HashMap<u64, ChainConfig>,
}

pub struct ChainExecutionContext {
    pub db_connection_pool: Pool<ConnectionManager<PgConnection>>,
    pub chain_id: u64,
    pub update_interval: Duration,
    pub epoch_interval_updates: u64,
    pub reorg_offset: u8,
    pub blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    // pub amm_subgraph_clients: HashMap<String, Arc<AmmSubgraphClient>>,
}
