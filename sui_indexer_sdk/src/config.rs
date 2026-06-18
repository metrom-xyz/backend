use serde::Deserialize;

/// Database connection settings shared by Sui indexers.
#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub pool_size: Option<u32>,
    pub ca_certificate_path: Option<String>,
}
