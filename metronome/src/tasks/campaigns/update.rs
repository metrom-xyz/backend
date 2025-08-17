use std::sync::Arc;

use metrom_commons::types::chain_type::ChainType;
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;
use tokio::try_join;
use tracing::Instrument;

use super::{
    index::{self},
    process,
};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, db::Db, s3::S3Client};

#[derive(Clone)]
pub struct UpdateCampaignsParams {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub db: Arc<Db>,
    pub s3: Arc<S3Client>,
    pub data_manager: Arc<DataManagerClient>,
    pub data_sources: Arc<DataSourcesRegistry>,
    pub resolver: Arc<ResolverClient>,
}

pub async fn update_campaigns(params: Arc<UpdateCampaignsParams>) {
    tracing::info!("Updating campaigns");

    let latest_valid_block = match params
        .resolver
        .resolve_latest_safe_block(params.chain_type, params.chain_id)
        .await
    {
        Ok(res) => res,
        Err(err) => {
            tracing::error!(
                "Could not resolve latest safe block number, skipping update cycle: {err:?}"
            );
            return;
        }
    };

    let metrom_data_source = match params
        .data_sources
        .try_get_metrom(params.chain_type, params.chain_id)
    {
        Ok(data_source) => data_source,
        Err(err) => {
            tracing::error!(
                "Could not get Metrom data source, skipping indexing/processing task: {err:?}"
            );
            return;
        }
    };

    if let Err(err) = try_join!(
        index::index_campaigns(
            params.chain_type,
            params.chain_id,
            params.db.clone(),
            params.s3.clone(),
            params.data_manager.clone(),
            latest_valid_block.number,
            metrom_data_source,
            params.resolver.clone(),
        )
        .in_current_span(),
        process::process_campaigns(
            params.chain_type,
            params.chain_id,
            params.db.clone(),
            latest_valid_block.timestamp,
            params.resolver.clone(),
            params.data_sources.clone(),
        )
        .in_current_span()
    ) {
        tracing::error!("An error occurred in a campaigns indexing/processing task: {err:?}");
    }
}
