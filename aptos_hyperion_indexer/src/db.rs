pub mod checkpoints;
pub mod pools;
pub mod positions;
pub mod ticks;
pub mod tokens;

use std::time::Duration;

use anyhow::Context;
use metrom_commons::db;

#[derive(Clone)]
pub struct Db {
    pool: deadpool_postgres::Pool,
    stale_data_timeout: Duration,
}

impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
        pool_size: usize,
        stale_data_timeout_seconds: u64,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            pool: db::connect(connection_string, ca_certificate_path, pool_size)
                .await
                .context("Could not connect to the database")?,
            stale_data_timeout: Duration::from_secs(stale_data_timeout_seconds),
        })
    }
}
