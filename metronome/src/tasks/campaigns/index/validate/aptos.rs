use std::sync::Arc;

use metrom_commons::subgraphs::metrom::IndexedSubgraphCampaign;
use metrom_resolver_client::ResolverClient;

use crate::{
    db::indexing::IndexingBundle, tasks::campaigns::index::validate::mark_indexed_campaign_invalid,
};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, s3::S3Client};

pub async fn validate(
    _chain_id: i32,
    _resolver_client: Arc<ResolverClient>,
    _s3: Arc<S3Client>,
    _data_manager_client: Arc<DataManagerClient>,
    indexed_campaign: IndexedSubgraphCampaign,
) -> IndexingBundle {
    // TODO: add support for Aptos campaigns
    mark_indexed_campaign_invalid(indexed_campaign)
}
