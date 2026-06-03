mod aptos;
mod commons;
mod evm;
mod sui;
mod svm;

use std::sync::Arc;

use alloy::primitives::B256;
use metrom_commons::types::{chain_type::ChainType, specification::Specification};
use metrom_data_sources::{
    registry::DataSourcesRegistry, traits::metrom::IndexedCampaign as RawIndexedCampaign,
};
use metrom_resolver_client::ResolverClient;

use crate::{
    db::indexing::{IndexedCampaign, IndexingBundle},
    specification::SpecificationExt,
    unwrap_or_mark_as_invalid,
};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, s3::S3Client};

pub async fn validate(
    chain_type: ChainType,
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    s3: Arc<S3Client>,
    data_manager_client: Arc<DataManagerClient>,
    indexed_campaign: RawIndexedCampaign,
) -> IndexingBundle {
    let kind = unwrap_or_mark_as_invalid!(
        (indexed_campaign.kind as i32).try_into(),
        indexed_campaign,
        "Could not decode kind {} for campaign with id {}, marking the campaign as invalid: {:?}",
        indexed_campaign.kind,
        indexed_campaign.id
    );

    let mut specification = None;

    if let Some(specification_hash) = indexed_campaign.specification_hash
        && !specification_hash.is_zero()
    {
        tracing::info!(
            "Validating specification with hash {} for campaign with id {}",
            specification_hash,
            indexed_campaign.id
        );

        specification = Some(unwrap_or_mark_as_invalid!(
            resolve_specification(s3, specification_hash).await,
            indexed_campaign,
            "The campaign with id {} has an invalid specification, marking it as invalid: {:?}",
            indexed_campaign.id
        ));

        if let Err(err) = data_manager_client.persist_hash(specification_hash).await {
            tracing::error!(
                "An error occurred while trying to persist the specification {} for campaign {}: the processing will continue, but address immediately: {:?}",
                specification_hash,
                indexed_campaign.id,
                err
            );
        }
    }

    let target = unwrap_or_mark_as_invalid!(
        match chain_type {
            ChainType::Evm =>
                evm::extract_target(
                    data_sources_registry.clone(),
                    resolver_client.clone(),
                    chain_id,
                    specification.as_ref(),
                    &indexed_campaign.data,
                    kind
                )
                .await,
            ChainType::Aptos =>
                aptos::extract_target(
                    data_sources_registry.clone(),
                    resolver_client.clone(),
                    chain_id,
                    specification.as_ref(),
                    &indexed_campaign.data,
                    kind
                )
                .await,
            ChainType::Svm =>
                svm::extract_target(
                    data_sources_registry.clone(),
                    resolver_client.clone(),
                    chain_id,
                    specification.as_ref(),
                    &indexed_campaign.data,
                    kind
                )
                .await,
            ChainType::Sui =>
                sui::extract_target(
                    data_sources_registry.clone(),
                    resolver_client.clone(),
                    chain_id,
                    specification.as_ref(),
                    &indexed_campaign.data,
                    kind
                )
                .await,
        },
        indexed_campaign,
        "Could not extract target for indexed campaign with id {}, marking it as invalid: {:?}",
        indexed_campaign.id
    );

    IndexingBundle {
        campaign: IndexedCampaign {
            id: indexed_campaign.id,
            from: indexed_campaign.from,
            to: indexed_campaign.to,
            valid: true,
            created_at: indexed_campaign.created_at,
            points: indexed_campaign
                .distributables
                .first()
                .is_some_and(|distributable| distributable.asset.is_zero()),
        },
        target: Some(target),
        distributables: indexed_campaign.distributables,
        specification,
    }
}

async fn resolve_specification(s3: Arc<S3Client>, hash: B256) -> anyhow::Result<Specification> {
    s3.fetch_specification(hash).await?.validate()
}

fn mark_indexed_campaign_invalid(campaign: RawIndexedCampaign) -> IndexingBundle {
    IndexingBundle {
        campaign: IndexedCampaign {
            id: campaign.id,
            from: campaign.from,
            to: campaign.to,
            valid: false,
            created_at: campaign.created_at,
            points: campaign
                .distributables
                .first()
                .is_some_and(|distributable| distributable.asset.is_zero()),
        },
        target: None,
        distributables: campaign.distributables,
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
