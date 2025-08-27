pub mod campaigns;
pub mod checkpoints;
pub mod claims;
pub mod distribute_rewards;
pub mod metroms;
pub mod tokens;
pub mod transactions;
pub mod whitelisted_tokens;

use anyhow::Context;
use metrom_commons::db;
use tracing::Instrument;

#[derive(Clone)]
pub struct Db {
    pool: deadpool_postgres::Pool,
}

impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
        pool_size: usize,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            pool: db::connect(connection_string, ca_certificate_path, pool_size)
                .in_current_span()
                .await
                .context("Could not connect to the database")?,
        })
    }
}
