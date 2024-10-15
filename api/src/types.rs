use std::{collections::HashMap, net::IpAddr, sync::Arc};

use metrom_resolver_client::ResolverClient;
use serde::Deserialize;

use crate::{
    db::Db,
    subgraph::{amm::AmmSubgraphClient, metrom::MetromSubgraphClient},
};

#[derive(Clone)]
pub struct CallContext {
    pub db: Arc<Db>,
    pub metrom_subgraph_clients: Arc<Vec<MetromSubgraphClient>>,
    pub amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
    pub resolver: Arc<ResolverClient>,
}

#[derive(Debug, Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ResolverConfig {
    pub endpoint: String,
}

#[derive(Debug, Deserialize)]
pub struct ApiConfig {
    pub host: IpAddr,
    pub port: u16,
}

#[derive(Debug, Deserialize)]
pub struct ChainConfig {
    pub metrom_subgraph_url: String,
    pub amm_subgraph_urls: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub resolver: ResolverConfig,
    pub api: ApiConfig,
    pub pools_mininum_usd_tvl: f64,
    pub chains: HashMap<i32, ChainConfig>,
}
