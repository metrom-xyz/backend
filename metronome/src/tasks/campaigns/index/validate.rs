pub mod aptos;
pub mod evm;

use std::sync::Arc;

use alloy::primitives::B256;
use metrom_commons::{
    subgraphs::metrom::IndexedSubgraphCampaign,
    types::{campaign_kind::CampaignKind, specification::Specification},
};
use tracing::Instrument;

use crate::{
    db::indexing::{IndexedCampaign, IndexingBundle},
    specification::SpecificationExt,
};

#[cfg_attr(test, mockall_double::double)]
use crate::s3::S3Client;

async fn resolve_specification(s3: Arc<S3Client>, hash: B256) -> anyhow::Result<Specification> {
    s3.fetch_specification(hash)
        .in_current_span()
        .await?
        .validate()
}

fn mark_indexed_campaign_invalid(campaign: IndexedSubgraphCampaign) -> IndexingBundle {
    IndexingBundle {
        campaign: IndexedCampaign {
            id: campaign.id,
            from: campaign.from,
            to: campaign.to,
            valid: false,
            created_at: campaign.created_at,
            kind: CampaignKind::AmmPoolLiquidity,
        },
        target: None,
        distributables: campaign.distributables.into(),
        specification: None,
    }
}

#[macro_export]
macro_rules! unwrap_or_mark_as_invalid {
    ($result:expr, $indexed_campaign:expr, $message:expr, $($tracing_params:expr),+) => {
        match $result {
            Ok(out) => out,
            Err(err) => {
                tracing::error!($message, $($tracing_params),+, err);
                return mark_indexed_campaign_invalid($indexed_campaign);
            }
        }
    };
}
