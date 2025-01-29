use std::{collections::HashSet, sync::Arc};

use alloy::{
    primitives::{Address, B256},
    sol_types::{
        sol_data::{Address as SolAddress, Array as SolArray, String as SolString},
        SolType,
    },
};
use metrom_commons::types::specification::Specification;
use metrom_resolver_client::{ResolveError, ResolverClient};
use thiserror::Error;

use crate::{
    db::indexing::{
        IndexedAmmPool, IndexedCampaign, IndexedGoal, IndexedLiquityV2Target, IndexingBundle,
    },
    s3::FetchSpecificationError,
    specification::{SpecificationExt, ValidateRawCampaignSpecificationError},
    subgraph::IndexedSubgraphCampaign,
};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, s3::S3Client};

const MAX_LIQUITY_V2_COLLATERALS_FILTER_LENGTH: usize = 10;

#[tracing::instrument(skip_all)]
pub async fn validate(
    chain_id: i32,
    resolver: Arc<ResolverClient>,
    s3: Arc<S3Client>,
    data_manager_client: Arc<DataManagerClient>,
    indexed_campaign: IndexedSubgraphCampaign,
) -> IndexingBundle {
    let goal = match indexed_campaign.kind {
        1 => {
            let pool_address = match SolAddress::abi_decode(&indexed_campaign.data.0, true) {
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
        2 => match resolve_liquity_v2_campaign(chain_id, resolver, &indexed_campaign).await {
            Ok(target) => IndexedGoal::LiquityV2Debt(target),
            Err(err) => {
                tracing::error!(
                    "Could not resolve Liquity v2 target for campaign with id {}, marking the campaign as invalid: {:?}",
                    indexed_campaign.id,
                    err
                );
                return mark_indexed_campaign_invalid(indexed_campaign);
            }
        },
        3 => match resolve_liquity_v2_campaign(chain_id, resolver, &indexed_campaign).await {
            Ok(target) => IndexedGoal::LiquityV2Collateral(target),
            Err(err) => {
                tracing::error!(
                    "Could not resolve Liquity v2 target for campaign with id {}, marking the campaign as invalid: {:?}",
                    indexed_campaign.id,
                    err
                );
                return mark_indexed_campaign_invalid(indexed_campaign);
            }
        },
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

#[derive(Error, Debug)]
pub enum ResolveLiquityV2CampaignError {
    #[error("Could not decode data for campaign with id {0}")]
    DecodeData(B256, #[source] alloy::sol_types::Error),
    #[error("{0} collaterals provided in the filter for campaign with id {1}: maximum allowed amount: {MAX_LIQUITY_V2_COLLATERALS_FILTER_LENGTH}")]
    TooManyCollaterals(usize, B256),
    #[error("Could not resolve collaterals in chain for campaign with id {0}")]
    Resolve(B256, #[source] ResolveError),
    #[error("Could not resolve collateral {0} in chain for campaign with id {1}")]
    MissingResolvedCollateral(Address, B256),
}

async fn resolve_liquity_v2_campaign(
    chain_id: i32,
    resolver: Arc<ResolverClient>,
    indexed_campaign: &IndexedSubgraphCampaign,
) -> Result<IndexedLiquityV2Target, ResolveLiquityV2CampaignError> {
    type LiquityV2Data = (SolString, SolArray<SolAddress>);
    let (brand, collaterals) = LiquityV2Data::abi_decode(&indexed_campaign.data.0, true)
        .map_err(|err| ResolveLiquityV2CampaignError::DecodeData(indexed_campaign.id, err))?;

    let collaterals_len = collaterals.len();
    if collaterals_len > MAX_LIQUITY_V2_COLLATERALS_FILTER_LENGTH {
        Err(ResolveLiquityV2CampaignError::TooManyCollaterals(
            collaterals_len,
            indexed_campaign.id,
        ))?;
    }

    let collaterals: HashSet<Address> = collaterals.into_iter().collect();

    let resolved = resolver
        .resolve_liquity_v2_collaterals_in_chain_for_brand(
            chain_id,
            brand.clone(),
            collaterals.clone(),
        )
        .await
        .map_err(|err| ResolveLiquityV2CampaignError::Resolve(indexed_campaign.id, err))?;

    for address in collaterals.iter() {
        if !resolved.contains_key(address) {
            Err(ResolveLiquityV2CampaignError::MissingResolvedCollateral(
                *address,
                indexed_campaign.id,
            ))?;
        }
    }

    Ok(IndexedLiquityV2Target { brand, collaterals })
}
