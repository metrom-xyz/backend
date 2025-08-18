use std::sync::Arc;

use alloy::primitives::Bytes;
use metrom_commons::types::campaign_kind::CampaignKind;
use metrom_resolver_client::ResolverClient;

use crate::db::indexing::IndexedTarget;

pub async fn extract_target(
    _resolver_client: Arc<ResolverClient>,
    _chain_id: i32,
    _data: &Bytes,
    _kind: CampaignKind,
) -> anyhow::Result<IndexedTarget> {
    // TODO: add support for proper Aptos target extraction
    Ok(IndexedTarget::Empty)
}
