use std::{collections::HashSet, sync::Arc};

use alloy::{
    primitives::{Address, Bytes, B256},
    sol_types::SolType,
};
use metrom_commons::types::specification::Specification;
use metrom_resolver_client::{ResolveError, ResolverClient};
use thiserror::Error;

use crate::{
    db::indexing::{
        IndexedAmmPool, IndexedCampaign, IndexedLiquityV2Target, IndexedTarget, IndexingBundle,
    },
    s3::FetchSpecificationError,
    specification::{SpecificationExt, ValidateRawCampaignSpecificationError},
    subgraph::IndexedSubgraphCampaign,
};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, s3::S3Client};

const MAX_LIQUITY_V2_COLLATERALS_FILTER_LENGTH: usize = 10;

alloy::sol! {
    struct AmmPoolLiquidityData {
        address pool_address;
    }

    struct LiquityV2Data {
        string brand;
    }

    struct LiquityV2DataWithFilter {
        string brand;
        address[] collaterals;
    }
}

#[tracing::instrument(skip_all)]
pub async fn validate(
    chain_id: i32,
    resolver: Arc<ResolverClient>,
    s3: Arc<S3Client>,
    data_manager_client: Arc<DataManagerClient>,
    indexed_campaign: IndexedSubgraphCampaign,
) -> IndexingBundle {
    let target = match indexed_campaign.kind {
        1 => {
            let pool_address = match AmmPoolLiquidityData::abi_decode_params(
                &indexed_campaign.data,
                true,
            ) {
                Ok(data) => data.pool_address,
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
                Ok(resolved_pool) => IndexedTarget::AmmPoolLiquidity(IndexedAmmPool {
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
            match resolve_liquity_v2_campaign_target(chain_id, resolver, &indexed_campaign).await {
                Ok(target) => IndexedTarget::LiquityV2Debt(target),
                Err(err) => {
                    tracing::error!(
                    "Could not resolve Liquity v2 target for campaign with id {}, marking the campaign as invalid: {:?}",
                    indexed_campaign.id,
                    err
                );
                    return mark_indexed_campaign_invalid(indexed_campaign);
                }
            }
        }
        3 => {
            match resolve_liquity_v2_campaign_target(chain_id, resolver, &indexed_campaign).await {
                Ok(target) => IndexedTarget::LiquityV2Collateral(target),
                Err(err) => {
                    tracing::error!(
                    "Could not resolve Liquity v2 target for campaign with id {}, marking the campaign as invalid: {:?}",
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
        target: Some(target),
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
        target: None,
        distributables: campaign.distributables.into(),
        specification: None,
    }
}

#[derive(Error, Debug)]
pub enum ResolveLiquityV2CampaignTargetError {
    #[error("Could not decode data for campaign with id {0}")]
    DecodeData(Bytes, #[source] alloy::sol_types::Error),
    #[error("Too many collaterals provided in filter: {0}")]
    TooManyCollaterals(usize),
    #[error("Could not resolve collaterals {0:?} in chain for campaign with")]
    ResolveCollaterals(HashSet<Address>, #[source] ResolveError),
    #[error("Could not find resolved collateral {0} in chain {1}")]
    MissingResolvedCollateral(Address, i32),
}

async fn resolve_liquity_v2_campaign_target(
    chain_id: i32,
    resolver: Arc<ResolverClient>,
    indexed_campaign: &IndexedSubgraphCampaign,
) -> Result<IndexedLiquityV2Target, ResolveLiquityV2CampaignTargetError> {
    let (brand, collaterals): (String, HashSet<Address>) = if let Ok(data) =
        LiquityV2Data::abi_decode_params(&indexed_campaign.data, true)
    {
        (data.brand, HashSet::new())
    } else {
        let data = LiquityV2DataWithFilter::abi_decode_params(&indexed_campaign.data, true)
            .map_err(|err| {
                ResolveLiquityV2CampaignTargetError::DecodeData(indexed_campaign.data.clone(), err)
            })?;
        (
            data.brand,
            data.collaterals
                .into_iter()
                .filter(|collateral| *collateral != Address::ZERO)
                .collect(),
        )
    };

    let collaterals_len = collaterals.len();
    if collaterals_len > MAX_LIQUITY_V2_COLLATERALS_FILTER_LENGTH {
        Err(ResolveLiquityV2CampaignTargetError::TooManyCollaterals(
            collaterals_len,
        ))?;
    }

    let resolved = resolver
        .resolve_liquity_v2_collaterals_in_chain_for_brand(
            chain_id,
            brand.clone(),
            collaterals.clone(),
        )
        .await
        .map_err(|err| {
            ResolveLiquityV2CampaignTargetError::ResolveCollaterals(collaterals.clone(), err)
        })?;

    for address in collaterals.iter() {
        if !resolved.contains_key(address) {
            Err(
                ResolveLiquityV2CampaignTargetError::MissingResolvedCollateral(*address, chain_id),
            )?;
        }
    }

    Ok(IndexedLiquityV2Target { brand, collaterals })
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_liquity_v2_abi_decode() {
        let data = "0x0000000000000000000000001000000000000000000000000000000000000020"
            .parse::<Bytes>()
            .unwrap();
        let decoded = AmmPoolLiquidityData::abi_decode_params(&data, true).unwrap();
        assert_eq!(
            decoded.pool_address,
            "1000000000000000000000000000000000000020"
                .parse::<Address>()
                .unwrap()
        );

        let data = "0x000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000000000000076c69717569747900000000000000000000000000000000000000000000000000".parse::<Bytes>().unwrap();
        let decoded = LiquityV2Data::abi_decode_params(&data, true).unwrap();
        assert_eq!(decoded.brand, "liquity");

        let data = "0x0000000000000000000000000000000000000000000000000000000000000040000000000000000000000000000000000000000000000000000000000000008000000000000000000000000000000000000000000000000000000000000000076c697175697479000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000".parse::<Bytes>().unwrap();
        let decoded = LiquityV2DataWithFilter::abi_decode_params(&data, true).unwrap();
        assert_eq!(decoded.brand, "liquity");
        assert!(decoded.collaterals.is_empty());

        let data = "0x0000000000000000000000000000000000000000000000000000000000000040000000000000000000000000000000000000000000000000000000000000008000000000000000000000000000000000000000000000000000000000000000076c6971756974790000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000000".parse::<Bytes>().unwrap();
        let decoded = LiquityV2DataWithFilter::abi_decode_params(&data, true).unwrap();
        assert_eq!(decoded.brand, "liquity");
        assert_eq!(decoded.collaterals, vec![Address::ZERO]);

        let data = "0x000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000000000000076c69717569747900000000000000000000000000000000000000000000000000".parse::<Bytes>().unwrap();
        let decoded = LiquityV2Data::abi_decode_params(&data, true).unwrap();
        assert_eq!(decoded.brand, "liquity");
    }
}
