mod db;
mod indexers;
mod rpc_provider;
mod types;
mod utils;

use std::sync::Arc;
use std::time::Duration;

use alloy::eips::BlockNumberOrTag;
use alloy::providers::Provider;
use anyhow::Context;
use hypersync_client::{Client, SerializationFormat};
use metrom_chain_adapter_client::ChainAdapterClient;
use tokio::task::JoinSet;
use tokio::time::sleep;
use tracing::{Instrument, error_span};

use crate::rpc_provider::get_chain_http_provider;
use crate::{
    indexers::factory::FactoryIndexer,
    indexers::pools_and_nft_position_manager::PoolAndNftPositionManagerIndexer, types::ChainConfig,
    types::Config,
};

use crate::db::Db;

pub const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(20);

#[tokio::main]
pub async fn main() -> anyhow::Result<()> {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db_pool = metrom_commons::db::connect(
        config.db.connection_string,
        config.db.ca_certificate_path,
        config.db.pool_size,
    )
    .await
    .expect("Could not connect to the database");

    let mut tasks = JoinSet::new();

    for (chain_id, chain_config) in config.chains {
        let chain_adapter_client = ChainAdapterClient::new(
            chain_id,
            config.evm_chain_adapter_endpoint.clone(),
            CHAIN_ADAPTER_TIMEOUT,
        )
        .map(Arc::new)
        .expect("Could not build chain adapter client");

        tasks.spawn(
            start_indexer(
                chain_id,
                chain_adapter_client,
                db_pool.clone(),
                config.hypersync_api_token.clone(),
                chain_config,
            )
            .instrument(error_span!("indexer", chain = chain_id)),
        );
    }

    if let Some(res) = tasks.join_next().in_current_span().await {
        anyhow::bail!("An indexing task stopped, address immediately: {res:?}");
    }

    Ok(())
}

pub async fn start_indexer(
    chain_id: i32,
    chain_adapter_client: Arc<ChainAdapterClient>,
    db_pool: deadpool_postgres::Pool,
    hypersync_api_token: String,
    chain_config: ChainConfig,
) -> anyhow::Result<()> {
    let db = Db::connect(chain_id, db_pool);

    let poll_interval = Duration::from_secs(chain_config.poll_interval_seconds);

    let rpc_client =
        get_chain_http_provider(chain_id, chain_config.rpc_url).with_context(|| {
            format!("Could not initialize RPC provider for chain with id {chain_id}")
        })?;

    let hypersync_client = Client::builder()
        .chain_id(chain_id as u64)
        .api_token(hypersync_api_token)
        .serialization_format(SerializationFormat::CapnProto {
            should_cache_queries: false,
        })
        .build()
        .with_context(|| {
            format!("Could not build HyperSync client for chain with id {chain_id}")
        })?;

    let factory_indexer =
        FactoryIndexer::new(hypersync_client.clone(), chain_config.factory_address);

    let mut pools_and_nft_positions_manager_indexer = PoolAndNftPositionManagerIndexer::new(
        hypersync_client.clone(),
        chain_config.nft_position_manager_address,
    );

    let mut from_block_number = db
        .get_latest_indexed_block()
        .await
        .context("Could not get latest indexed block from database")?
        .unwrap_or(chain_config.start_block);

    loop {
        let to_block_number = from_block_number + chain_config.indexing_blocks_interval;

        let mut atomic_db = db
            .begin_indexing_batch(chain_adapter_client.clone())
            .await
            .context("Could not begin new indexing batch")?;

        factory_indexer
            .index(&mut atomic_db, from_block_number, to_block_number)
            .await
            .with_context(|| {
                format!(
                    "Could not index factory from block {from_block_number} to {to_block_number}"
                )
            })?;

        let tip_height = pools_and_nft_positions_manager_indexer
            .index(&mut atomic_db, from_block_number, to_block_number)
            .await
            .with_context(|| format!("Could not index pools and NFT position managers"))?;

        // poll more slowly when caught up with the tip
        if to_block_number == tip_height {
            tracing::info!("Sleeping before polling again since chain tip was reached");
            sleep(poll_interval).await;
        }

        let to_block = rpc_client
            .get_block_by_number(BlockNumberOrTag::Number(to_block_number))
            .await
            .with_context(|| format!("Could not fetch on-chain block at height {to_block_number} in chain with id {chain_id}"))?
            .with_context(|| format!("No on-chain block at height {to_block_number} in chain with id {chain_id}"))?;

        atomic_db
            .commit_indexing_batch(to_block, chain_config.stale_data_cutoff_seconds)
            .await
            .context("Could not commit indexing batch")?;

        from_block_number = to_block_number;
    }
}
