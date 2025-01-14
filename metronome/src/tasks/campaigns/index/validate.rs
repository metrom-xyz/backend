use std::sync::Arc;

use alloy::{primitives::B256, sol_types::SolType};
use metrom_commons::types::specification::Specification;
use metrom_resolver_client::ResolverClient;
use thiserror::Error;

use crate::{
    db::indexing::{IndexedAmmPool, IndexedCampaign, IndexedGoal, IndexingBundle},
    liquity_v2s_registry::LiquityV2sRegistry,
    s3::FetchSpecificationError,
    specification::{SpecificationExt, ValidateRawCampaignSpecificationError},
    subgraph::IndexedSubgraphCampaign,
};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, s3::S3Client};

#[tracing::instrument(skip_all)]
pub async fn validate(
    chain_id: i32,
    resolver: Arc<ResolverClient>,
    s3: Arc<S3Client>,
    data_manager_client: Arc<DataManagerClient>,
    liquity_v2s_registry: Arc<LiquityV2sRegistry>,
    indexed_campaign: IndexedSubgraphCampaign,
) -> IndexingBundle {
    let goal = match indexed_campaign.kind {
        1 => {
            let pool_address = match alloy::sol_types::sol_data::Address::abi_decode(
                &indexed_campaign.data.0,
                true,
            ) {
                Ok(address) => address,
                Err(err) => {
                    tracing::error!(
                            "Could not decode data for campaign with id {}, marking the campaign as invalid: {:?}",
                            indexed_campaign.id,
                            err
                        );
                    return mark_indexed_campaign_invalid(indexed_campaign);
                }
            };

            match resolver
                .resolve_amm_pool_without_tvl(chain_id, pool_address)
                .await
            {
                Ok(resolved_pool) => IndexedGoal::AmmPoolLiquidity(IndexedAmmPool {
                    address: pool_address,
                    dex: resolved_pool.dex,
                    amm: resolved_pool.amm,
                }),
                Err(err) => {
                    tracing::error!(
                        "Could not resolve pool for campaign with id {}, marking the campaign as invalid: {:?}",
                        indexed_campaign.id,
                        err
                    );
                    return mark_indexed_campaign_invalid(indexed_campaign);
                }
            }
        }
        2 => {
            let liquity_brand = match alloy::sol_types::sol_data::String::abi_decode(
                &indexed_campaign.data.0,
                true,
            ) {
                Ok(liquity_brand) => liquity_brand,
                Err(err) => {
                    tracing::error!(
                            "Could not decode data for campaign with id {}, marking the campaign as invalid: {:?}",
                            indexed_campaign.id,
                            err
                        );
                    return mark_indexed_campaign_invalid(indexed_campaign);
                }
            };

            match liquity_v2s_registry.try_get(liquity_brand.clone()) {
                Ok(_) => IndexedGoal::LiquityV2Debt(liquity_brand),
                Err(err) => {
                    tracing::error!(
                        "Unsupported Liquity v2 brand {} specified for campaign with id {}, marking the campaign as invalid: {:?}",
                        liquity_brand,
                        indexed_campaign.id,
                        err
                    );
                    return mark_indexed_campaign_invalid(indexed_campaign);
                }
            }
        }
        kind => {
            tracing::error!(
                "Unsupported kind {} for campaign with id {}, marking the campaign as invalid",
                kind,
                indexed_campaign.id
            );
            return mark_indexed_campaign_invalid(indexed_campaign);
        }
    };

    let mut specification = None;

    if !indexed_campaign.specification_hash.is_zero() {
        tracing::info!(
            "Validating specification with hash {} for campaign with id {}",
            indexed_campaign.specification_hash,
            indexed_campaign.id
        );

        match resolve_specification(s3, indexed_campaign.specification_hash).await {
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
            .persist_hash(indexed_campaign.specification_hash)
            .await
        {
            tracing::error!(
                "An error occurred while trying to persist the specification {} for campaign {}: the processing will continue, but address immediately: {:?}",
                indexed_campaign.specification_hash,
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
            valid: true,
            created_at: indexed_campaign.created_at,
        },
        goal: Some(goal),
        distributables: indexed_campaign.distributables.into(),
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
            valid: false,
            created_at: campaign.created_at,
        },
        goal: None,
        distributables: campaign.distributables.into(),
        specification: None,
    }
}
