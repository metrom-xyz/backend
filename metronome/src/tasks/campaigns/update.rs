use std::sync::Arc;

use metrom_commons::types::chain_type::ChainType;
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;

use super::{index, process};
use crate::db::campaigns::process::KindFilter;

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, db::Db, s3::S3Client};

#[derive(Clone)]
pub struct IndexCampaignsParams {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub db: Arc<Db>,
    pub s3: Arc<S3Client>,
    pub data_manager: Arc<DataManagerClient>,
    pub data_sources: Arc<DataSourcesRegistry>,
    pub resolver: Arc<ResolverClient>,
}

pub async fn index_campaigns(params: Arc<IndexCampaignsParams>) {
    tracing::info!("Indexing campaigns");

    let latest_valid_block = match params
        .resolver
        .resolve_latest_safe_block(params.chain_type, params.chain_id)
        .await
    {
        Ok(res) => res,
        Err(err) => {
            tracing::error!(
                "Could not resolve latest safe block number, skipping indexing cycle: {err:?}"
            );
            return;
        }
    };

    if let Err(err) = index::index_campaigns(
        params.chain_type,
        params.chain_id,
        params.db.clone(),
        params.s3.clone(),
        params.data_manager.clone(),
        latest_valid_block,
        params.data_sources.clone(),
        params.resolver.clone(),
    )
    .await
    {
        tracing::error!("An error occurred while indexing campaigns: {err:?}");
    }
}

#[derive(Clone)]
pub struct ProcessCampaignsParams {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub db: Arc<Db>,
    pub data_sources: Arc<DataSourcesRegistry>,
    pub resolver: Arc<ResolverClient>,
    /// `None` → process all kinds. `Some(IncludeOnly(_))` → process only those
    /// kinds (used by per-kind override tasks). `Some(Exclude(_))` → process
    /// every kind except those (used by the base task to skip kinds that have
    /// their own override task).
    pub kind_filter: Option<KindFilter>,
}

pub async fn process_campaigns(params: Arc<ProcessCampaignsParams>) {
    tracing::info!("Processing campaigns");

    let latest_valid_block = match params
        .resolver
        .resolve_latest_safe_block(params.chain_type, params.chain_id)
        .await
    {
        Ok(res) => res,
        Err(err) => {
            tracing::error!(
                "Could not resolve latest safe block number, skipping processing cycle: {err:?}"
            );
            return;
        }
    };

    if let Err(err) = process::process_campaigns(
        params.chain_type,
        params.chain_id,
        params.db.clone(),
        latest_valid_block.timestamp,
        params.resolver.clone(),
        params.data_sources.clone(),
        params.kind_filter.clone(),
    )
    .await
    {
        tracing::error!("An error occurred while processing campaigns: {err:?}");
    }
}
