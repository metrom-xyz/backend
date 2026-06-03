use std::sync::Arc;

use alloy::primitives::Bytes;
use metrom_commons::types::{
    campaign_kind::CampaignKind,
    campaign_target::{CampaignTarget, EmptyTarget},
    specification::Specification,
};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;

pub async fn extract_target(
    _data_sources_registry: Arc<DataSourcesRegistry>,
    _resolver_client: Arc<ResolverClient>,
    _chain_id: i32,
    _specification: Option<&Specification>,
    _data: &Bytes,
    kind: CampaignKind,
) -> anyhow::Result<CampaignTarget> {
    match kind {
        CampaignKind::Test => Ok(CampaignTarget::Empty(EmptyTarget {})),
        _ => anyhow::bail!("Target decoding for campaign with type {kind} is not supported on Sui"),
    }
}
