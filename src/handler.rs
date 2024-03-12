use std::time::Duration;

use diesel::{
    r2d2::{ConnectionManager, Pool},
    PgConnection,
};
use tokio::time::interval;

use crate::commons::ChainConfig;

pub async fn handle_active_campaigns(
    _chain_id: u32,
    chain_config: ChainConfig,
    _db_connection_pool: Pool<ConnectionManager<PgConnection>>,
) -> anyhow::Result<()> {
    let duration = Duration::from_secs(chain_config.update_interval_seconds as u64);
    let mut interval = interval(duration);

    tracing::info!("answering active oracles every {}s", duration.as_secs());

    loop {
        interval.tick().await;

        tracing::error!("would run active campaigns handler for chain");
    }
}
