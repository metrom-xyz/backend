use std::{collections::HashMap, sync::Arc, time::Duration};

use futures::TryFutureExt;
use metrom_commons::types::{BigDecimal, BigUint};
use thiserror::Error;
use tokio::try_join;

#[cfg_attr(test, mockall_double::double)]
use crate::{
    data_manager::DataManagerClient,
    db::Db,
    s3::S3Client,
    subgraph::{AmmSubgraphClient, BlocksSubgraphClient, MetromSubgraphClient},
};

use super::{
    index::{self, IndexCampaignsError},
    process::{self, ProcessCampaignsError},
};

#[derive(Error, Debug)]
enum InnerTaskError {
    #[error("Could not finish the indexing task")]
    Index(#[source] IndexCampaignsError),
    #[error("Could not finish the processing task")]
    Process(#[source] ProcessCampaignsError),
}

#[derive(Clone)]
pub struct UpdateCampaignsParams {
    pub db: Db,
    pub s3: Arc<S3Client>,
    pub data_manager_client: Arc<DataManagerClient>,
    pub reorg_offset: BigUint,
    pub min_position_value_usd: BigDecimal,
    pub min_update_value_usd: BigDecimal,
    pub stale_measurements_limit: Duration,
    pub blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    pub metrom_subgraph_client: Arc<MetromSubgraphClient>,
    pub amm_subgraph_clients: Arc<HashMap<String, Arc<AmmSubgraphClient>>>,
}

#[tracing::instrument(skip_all)]
pub async fn update_campaigns(params: Arc<UpdateCampaignsParams>) {
    tracing::info!("Updating campaigns");

    let latest_valid_block = match params
        .blocks_subgraph_client
        .fetch_latest_block(&params.reorg_offset)
        .await
    {
        Ok(res) => res,
        Err(err) => {
            tracing::error!(
                error = ?err,
                "Could not fetch latest block number with reorg offset, skipping update cycle"
            );
            return;
        }
    };

    if let Err(err) = try_join!(
        index::index_campaigns(
            params.db.clone(),
            params.s3.clone(),
            params.data_manager_client.clone(),
            params.stale_measurements_limit,
            latest_valid_block.number.clone(),
            params.metrom_subgraph_client.clone(),
        )
        .map_err(InnerTaskError::Index),
        process::process_campaigns(
            params.db.clone(),
            params.stale_measurements_limit,
            params.min_position_value_usd.clone(),
            params.min_update_value_usd.clone(),
            latest_valid_block.timestamp,
            params.blocks_subgraph_client.clone(),
            params.amm_subgraph_clients.clone(),
        )
        .map_err(InnerTaskError::Process)
    ) {
        tracing::error!("An error occurred in a campaigns indexing/processing task: {err:?}");
    }
}
