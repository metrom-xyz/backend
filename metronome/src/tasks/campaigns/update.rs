use std::sync::Arc;

use metrom_resolver_client::ResolverClient;
use tokio::try_join;
use tracing::Instrument;

use super::{
    index::{self},
    process,
};
use crate::protocols_subgraph_registry::ProtocolsSubgraphRegistry;

#[cfg_attr(test, mockall_double::double)]
use metrom_commons::subgraphs::{blocks::BlocksSubgraphClient, metrom::MetromSubgraphClient};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, db::Db, s3::S3Client};

#[derive(Clone)]
pub struct UpdateCampaignsParams {
    pub chain_id: i32,
    pub db: Arc<Db>,
    pub s3: Arc<S3Client>,
    pub data_manager_client: Arc<DataManagerClient>,
    pub reorg_offset: i32,
    pub blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    pub metrom_subgraph_client: Arc<MetromSubgraphClient>,
    pub protocols_subgraph_registry: Arc<ProtocolsSubgraphRegistry>,
    pub resolver: Arc<ResolverClient>,
}

pub async fn update_campaigns(params: Arc<UpdateCampaignsParams>) {
    tracing::info!("Updating campaigns");

    let latest_valid_block = match params
        .blocks_subgraph_client
        .fetch_latest_block(params.reorg_offset)
        .in_current_span()
        .await
    {
        Ok(res) => res,
        Err(err) => {
            tracing::error!(
                "Could not fetch latest block number with reorg offset, skipping update cycle: {err:?}"
            );
            return;
        }
    };

    if let Err(err) = try_join!(
        index::index_campaigns(
            params.chain_id,
            params.db.clone(),
            params.s3.clone(),
            params.data_manager_client.clone(),
            latest_valid_block.number,
            params.metrom_subgraph_client.clone(),
            params.resolver.clone(),
        )
        .in_current_span(),
        process::process_campaigns(
            params.chain_id,
            params.db.clone(),
            latest_valid_block.timestamp,
            params.blocks_subgraph_client.clone(),
            params.protocols_subgraph_registry.clone(),
        )
        .in_current_span()
    ) {
        tracing::error!("An error occurred in a campaigns indexing/processing task: {err:?}");
    }
}
