mod config;

use metrom_commons::BigUint;

pub use config::Config;
pub use config::DbConfig;

pub struct ChainInfo {
    pub id: BigUint,
    pub name: String,
}
