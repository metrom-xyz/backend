use std::{net::IpAddr, sync::Arc};

use serde::Deserialize;

use crate::db::Db;

#[derive(Debug, Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct BrandConfig {
    pub name: String,
    pub slug: String,
    pub liquidity_land_endpoint: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub host: IpAddr,
    pub port: u16,
    pub brand: BrandConfig,
}

pub struct AppState {
    pub db: Arc<Db>,
    pub brand: String,
    pub liquidity_land_endpoint: Option<String>,
}
