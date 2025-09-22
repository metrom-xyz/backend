use std::{collections::HashMap, net::IpAddr, sync::Arc};

use metrom_commons::types::chain_type::ChainType;
use metrom_resolver_client::ResolverClient;
use serde::Deserialize;

use crate::db::Db;

pub struct CallContext {
    pub db: Arc<Db>,
    pub resolver: Arc<ResolverClient>,
    pub supported_chains: HashMap<ChainType, Vec<i32>>,
}

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize)]
pub struct ApiConfig {
    pub host: IpAddr,
    pub port: u16,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub resolver_endpoint: String,
    pub api: ApiConfig,
    pub supported_chains: HashMap<ChainType, Vec<i32>>,
}
