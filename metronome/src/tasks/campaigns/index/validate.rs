use std::sync::Arc;

use metrom_commons::types::{BigUint, Campaign, Reward, Specification};
use thiserror::Error;

use crate::{
    s3::FetchRawSpecificationError,
    types::{
        validate_raw_campaign_specification, IndexedCampaign, IndexedSubgraphCampaign,
        ValidateRawCampaignSpecificationError,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, db::Db, s3::S3Client};

#[tracing::instrument(skip_all)]
pub async fn validate(
    chain_id: BigUint,
    db: Db,
    s3: Arc<S3Client>,
    data_manager_client: Arc<DataManagerClient>,
    indexed_campaign: IndexedSubgraphCampaign,
) -> IndexedCampaign {
    tracing::info!(
        "Validating specification with key {} for campaign with id {}",
        indexed_campaign.specification,
        indexed_campaign.id
    );

    match db
        .valid_pool_exists(&chain_id, &indexed_campaign.pool_address)
        .await
    {
        Ok(exists) => {
            if !exists {
                tracing::error!(
                    "The pool for campaign with id {} is invalid, marking the whole campaign as invalid",
                    indexed_campaign.id,
                );
                return mark_indexed_campaign_invalid(chain_id, indexed_campaign);
            }
        }
        Err(err) => {
            tracing::error!(
                "Could not determine whether the pool for campaign with id {} is valid or not, marking it as invalid: {:?}",
                indexed_campaign.id,
                err
            );
            return mark_indexed_campaign_invalid(chain_id, indexed_campaign);
        }
    };

    let mut specification = None;

    if !indexed_campaign.specification.is_zero() {
        match resolve_specification(chain_id.clone(), s3, &indexed_campaign).await {
            Ok(resolved_specification) => specification = Some(resolved_specification),
            Err(err) => {
                tracing::error!(
                    "The campaign with id {} has an invalid specification, marking it as invalid: {:?}",
                    indexed_campaign.id,
                    err
                );
                return mark_indexed_campaign_invalid(chain_id.clone(), indexed_campaign);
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

    IndexedCampaign {
        campaign: Campaign {
            chain_id: chain_id.clone(),
            id: indexed_campaign.id,
            from: indexed_campaign.from,
            to: indexed_campaign.to,
            pool_address: indexed_campaign.pool_address,
            tick: None,
            valid: true,
            created_at: indexed_campaign.created_at,
            updated_at: None,
            snapshotted_at: None,
        },
        rewards: indexed_campaign
            .rewards
            .into_iter()
            .map(|reward| Reward {
                chain_id: chain_id.clone(),
                campaign_id: indexed_campaign.id,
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
    Fetch(#[source] FetchRawSpecificationError),
    #[error("The campaign's specification is invalid")]
    Validate(#[source] ValidateRawCampaignSpecificationError),
}

async fn resolve_specification(
    chain_id: BigUint,
    s3: Arc<S3Client>,
    indexed_campaign: &IndexedSubgraphCampaign,
) -> Result<Specification, ResolveSpecificationError> {
    let raw_specification = s3
        .fetch_raw_specification(indexed_campaign.specification)
        .await
        .map_err(ResolveSpecificationError::Fetch)?;
    validate_raw_campaign_specification(chain_id.clone(), indexed_campaign.id, raw_specification)
        .map_err(ResolveSpecificationError::Validate)
}

fn mark_indexed_campaign_invalid(
    chain_id: BigUint,
    campaign: IndexedSubgraphCampaign,
) -> IndexedCampaign {
    IndexedCampaign {
        campaign: Campaign {
            chain_id: chain_id.clone(),
            id: campaign.id,
            from: campaign.from,
            to: campaign.to,
            pool_address: campaign.pool_address,
            tick: None,
            valid: false,
            created_at: campaign.created_at,
            updated_at: None,
            snapshotted_at: None,
        },
        rewards: campaign
            .rewards
            .into_iter()
            .map(|reward| Reward {
                chain_id: chain_id.clone(),
                campaign_id: campaign.id,
                token_address: reward.token,
                amount: reward.amount.clone(),
            })
            .collect(),
        specification: None,
    }
}
