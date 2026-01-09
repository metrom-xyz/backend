mod db;
mod indexers;
mod types;
mod utils;

use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use hypersync_client::{Client, SerializationFormat};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use crate::indexers::pools_and_nft_position_manager::PoolAndNftPositionManagerIndexer;
use crate::{indexers::factory::FactoryIndexer, types::Config};

use crate::db::Db;

pub const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(20);

#[tokio::main]
pub async fn main() -> anyhow::Result<()> {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let chain_adapter_client = ChainAdapterClient::new(
        config.chain_id,
        config.chain_adapter_endpoint,
        CHAIN_ADAPTER_TIMEOUT,
    )
    .map(Arc::new)
    .expect("Could not instantiate chain adapter client");

    let db = Db::connect(
        config.db.connection_string,
        config.db.ca_certificate_path,
        config.db.pool_size,
    )
    .await
    .map(Arc::new)
    .expect("Could not connect to the database");

    let client = Client::builder()
        .chain_id(config.chain_id as u64)
        .api_token(config.api_token)
        .serialization_format(SerializationFormat::CapnProto {
            should_cache_queries: false,
        })
        .build()
        .map(Arc::new)
        .unwrap();

    let pool_addresses = db
        .get_all_pool_addresses(config.chain_id)
        .await
        .with_context(|| {
            format!(
                "Could not get all pool addresses in chain with id {}",
                config.chain_id
            )
        })?;

    let factory_indexer = FactoryIndexer::new(client.clone(), config.factory_address);

    let mut pools_and_nft_positions_manager_indexer = PoolAndNftPositionManagerIndexer::new(
        config.chain_id,
        client.clone(),
        chain_adapter_client.clone(),
        db.clone(),
        config.nft_position_manager_address,
        pool_addresses,
    );

    let mut from_block = db
        .get_latest_indexed_block(config.chain_id)
        .await
        .context("Could not get latest indexed block from database")?
        .unwrap_or(config.start_block);
    let mut to_block = from_block + config.blocks_interval;

    loop {
        let bundle = factory_indexer
            .index(from_block, to_block)
            .await
            .with_context(|| {
                format!(
                    "Could not index factory from block {} to {}",
                    from_block, to_block
                )
            })?;
        to_block = bundle.next_block - 1;

        if !bundle.data.is_empty() {
            tracing::info!(
                "Found {} pools in range {} to {}",
                bundle.data.len(),
                from_block,
                to_block
            );
        }

        let indexed_pool_addresses: Vec<Address> = bundle.data.keys().copied().collect();

        pools_and_nft_positions_manager_indexer.extend_pool_addresses(indexed_pool_addresses);
        let bundle = pools_and_nft_positions_manager_indexer
            .index(from_block, to_block, bundle.data)
            .await
            .with_context(|| format!("Could not index pools and NFT position managers"))?;
        to_block = bundle.next_block;

        db.update_checkpoint(config.chain_id, to_block)
            .await
            .context("Could not update checkpoint")?;
        tracing::info!("Indexed up until block {}", to_block);

        from_block = to_block;
        to_block = from_block + config.blocks_interval;
    }
}
