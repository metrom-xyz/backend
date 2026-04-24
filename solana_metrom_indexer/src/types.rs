use serde::Deserialize;

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub pool_size: usize,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub rpc_url: String,
    pub chain_adapter_url: String,
    pub chain_id: i32,
    pub start_slot: u64,
}
