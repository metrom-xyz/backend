use std::sync::Arc;

use futures::TryFutureExt;
use metrom_resolver_client::ResolverClient;
use thiserror::Error;
use tokio::try_join;
use tracing::Instrument;

use super::{
    index::{self, IndexCampaignsError},
    process,
};
use crate::{
    amms_registry::AmmsRegistry, db::campaigns::process::GetProcessableCampaignsError,
    liquity_v2s_registry::LiquityV2sRegistry, subgraph::BlocksSubgraphClient,
};

#[cfg_attr(test, mockall_double::double)]
use crate::{
    data_manager::DataManagerClient, db::Db, s3::S3Client, subgraph::MetromSubgraphClient,
};

#[derive(Error, Debug)]
enum InnerTaskError {
    #[error("Could not finish the indexing task")]
    Index(#[source] IndexCampaignsError),
    #[error("Could not finish the processing task")]
    Process(#[source] GetProcessableCampaignsError),
}

#[derive(Clone)]
pub struct UpdateCampaignsParams {
    pub chain_id: i32,
    pub db: Arc<Db>,
    pub s3: Arc<S3Client>,
    pub data_manager_client: Arc<DataManagerClient>,
    pub reorg_offset: i32,
    pub blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    pub metrom_subgraph_client: Arc<MetromSubgraphClient>,
    pub amms_registry: Arc<AmmsRegistry>,
    pub liquity_v2s_registry: Arc<LiquityV2sRegistry>,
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
        .map_err(InnerTaskError::Index)
        .in_current_span(),
        process::process_campaigns(
            params.chain_id,
            params.db.clone(),
            latest_valid_block.timestamp,
            params.blocks_subgraph_client.clone(),
            params.amms_registry.clone(),
            params.liquity_v2s_registry.clone(),
        )
        .map_err(InnerTaskError::Process)
        .in_current_span()
    ) {
        tracing::error!("An error occurred in a campaigns indexing/processing task: {err:?}");
    }
}
