use std::net::IpAddr;

use metrom_commons::types::address::Address;
use metrom_sui_indexer_sdk::config::DbConfig;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Config {
    pub chain_id: i32,
    pub host: IpAddr,
    pub port: u16,
    pub db: DbConfig,
    pub cetus_package_id: Address,
    pub cetus_upgrade_package_ids: Vec<Address>,
    pub cetus_farms_package_id: Address,
    pub chain_adapter_url: String,
    pub graphql_url: String,
    pub graphql_max_rps: u32,
    pub remote_store_url: Option<String>,
    pub rpc_api_url: String,
    pub reconcile_interval_seconds: u64,
    pub activation_lead_seconds: u64,
    pub campaign_cooldown_seconds: u64,
    pub owner_refresh_interval_seconds: u64,
}
