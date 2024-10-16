use std::sync::Arc;

use alloy::primitives::B256;
use metrom_commons::types::specification::Specification;
use metrom_resolver_client::ResolverClient;
use thiserror::Error;

use crate::{
    db::indexing::{IndexedCampaign, IndexedReward, IndexingBundle},
    s3::FetchSpecificationError,
    specification::{SpecificationExt, ValidateRawCampaignSpecificationError},
    types::misc::IndexedSubgraphCampaign,
};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, s3::S3Client};

#[tracing::instrument(skip_all)]
pub async fn validate(
    chain_id: i32,
    minimum_usd_tvl: f64,
    resolver: Arc<ResolverClient>,
    s3: Arc<S3Client>,
    data_manager_client: Arc<DataManagerClient>,
    indexed_campaign: IndexedSubgraphCampaign,
) -> IndexingBundle {
    let amm = match resolver
        .resolve_pool(chain_id, indexed_campaign.pool_address, true)
        .await
    {
        Ok(resolved_pool) => {
            if resolved_pool
                .usd_tvl
                .map(|usd_tvl| usd_tvl < minimum_usd_tvl)
                .unwrap_or(true)
            {
                tracing::error!(
                    "The pool for campaign with id {} is invalid due to a no or too low USD TVL of {:?}, marking the whole campaign as invalid",
                    indexed_campaign.id,
                    resolved_pool.usd_tvl
                );
                return mark_indexed_campaign_invalid(indexed_campaign);
            }
            resolved_pool.amm
        }
        Err(err) => {
            tracing::error!(
                "Could not determine whether the pool for campaign with id {} is valid or not, marking it as invalid: {:?}",
                indexed_campaign.id,
                err
            );
            return mark_indexed_campaign_invalid(indexed_campaign);
        }
    };

    let mut specification = None;

    if !indexed_campaign.specification.is_zero() {
        tracing::info!(
            "Validating specification with key {} for campaign with id {}",
            indexed_campaign.specification,
            indexed_campaign.id
        );

        match resolve_specification(s3, indexed_campaign.specification).await {
            Ok(resolved_specification) => specification = Some(resolved_specification),
            Err(err) => {
                tracing::error!(
                    "The campaign with id {} has an invalid specification, marking it as invalid: {:?}",
                    indexed_campaign.id,
                    err
                );
                return mark_indexed_campaign_invalid(indexed_campaign);
            }
        };

        if let Err(err) = data_manager_client
            .persist_hash(indexed_campaign.specification)
            .await
        {
            tracing::error!(
                "An error occurred while trying to persist the specification {} for campaign {}: the processing will continue, but address immediately: {:?}",
                indexed_campaign.specification,
                indexed_campaign.id,
                err
            );
        }
    }

    IndexingBundle {
        campaign: IndexedCampaign {
            id: indexed_campaign.id,
            from: indexed_campaign.from,
            to: indexed_campaign.to,
            amm,
            pool_address: indexed_campaign.pool_address,
            valid: true,
            created_at: indexed_campaign.created_at,
        },
        rewards: indexed_campaign
            .rewards
            .into_iter()
            .map(|reward| IndexedReward {
                token_address: reward.token,
                amount: reward.amount,
            })
            .collect(),
        specification,
    }
}

#[derive(Error, Debug)]
pub enum ResolveSpecificationError {
    #[error("Could not fetch specification from S3")]
    Fetch(#[source] FetchSpecificationError),
    #[error("The campaign's specification is invalid")]
    Validate(#[source] ValidateRawCampaignSpecificationError),
}

async fn resolve_specification(
    s3: Arc<S3Client>,
    hash: B256,
) -> Result<Specification, ResolveSpecificationError> {
    s3.fetch_specification(hash)
        .await
        .map_err(ResolveSpecificationError::Fetch)?
        .validate()
        .map_err(ResolveSpecificationError::Validate)
}

fn mark_indexed_campaign_invalid(campaign: IndexedSubgraphCampaign) -> IndexingBundle {
    IndexingBundle {
        campaign: IndexedCampaign {
            id: campaign.id,
            from: campaign.from,
            to: campaign.to,
            amm: "n/a".into(),
            pool_address: campaign.pool_address,
            valid: false,
            created_at: campaign.created_at,
        },
        rewards: campaign
            .rewards
            .into_iter()
            .map(|reward| IndexedReward {
                token_address: reward.token,
                amount: reward.amount,
            })
            .collect(),
        specification: None,
    }
}
