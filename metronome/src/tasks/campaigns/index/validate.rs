use core::str;
use std::{collections::HashSet, str::Utf8Error, sync::Arc};

use alloy::{
    primitives::{Address, Bytes, B256},
    sol_types::SolType,
};
use metrom_commons::types::{campaign_kind::CampaignKind, specification::Specification};
use metrom_resolver_client::{ResolveError, ResolverClient};
use thiserror::Error;
use tracing::Instrument;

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

alloy::sol! {
    struct AmmPoolLiquidityData {
        address pool_address;
    }

    struct LiquityV2Data {
        bytes32 brand;
        address collateral;
    }
}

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

pub async fn validate(
    chain_id: i32,
    resolver: Arc<ResolverClient>,
    s3: Arc<S3Client>,
    data_manager_client: Arc<DataManagerClient>,
    indexed_campaign: IndexedSubgraphCampaign,
) -> IndexingBundle {
    let kind = unwrap_or_mark_as_invalid!(
        (indexed_campaign.kind as i32).try_into(),
        indexed_campaign,
        "Could not decode kind {} for campaign with id {}, marking the campaign as invalid: {:?}",
        indexed_campaign.kind,
        indexed_campaign.id
    );

    let target = match kind {
        CampaignKind::AmmPoolLiquidity => {
            let decoded_data = unwrap_or_mark_as_invalid!(
                AmmPoolLiquidityData::abi_decode_params(&indexed_campaign.data, true),
                indexed_campaign,
                "Could not decode data for campaign with id {}, marking the campaign as invalid: {:?}",
                indexed_campaign.id
            );
            let pool_address = decoded_data.pool_address;

            let resolved_pool = unwrap_or_mark_as_invalid!(
                resolver.resolve_amm_pool_without_tvl(chain_id, pool_address).in_current_span().await,
                indexed_campaign,
                "Could not resolve pool for campaign with id {}, marking the campaign as invalid: {:?}",
                indexed_campaign.id
            );

            IndexedTarget::AmmPoolLiquidity(IndexedAmmPool {
                address: pool_address,
                dex: resolved_pool.dex,
                amm: resolved_pool.amm,
            })
        }
        CampaignKind::LiquityV2Debt => IndexedTarget::LiquityV2Debt(unwrap_or_mark_as_invalid!(
            validate_liquity_v2_campaign(chain_id, resolver, &indexed_campaign).in_current_span().await,
            indexed_campaign,
            "Could not validate Liquity v2 debt campaign with id {}, marking the campaign as invalid: {:?}",
            indexed_campaign.id
        )),
        CampaignKind::LiquityV2StabilityPool => IndexedTarget::LiquityV2StabilityPool(unwrap_or_mark_as_invalid!(
            validate_liquity_v2_campaign(chain_id, resolver, &indexed_campaign).in_current_span().await,
            indexed_campaign,
            "Could not resolve Liquity v2 stability pool campaign with id {}, marking the campaign as invalid: {:?}",
            indexed_campaign.id
        )),
    };

    let mut specification = None;

    if !indexed_campaign.specification_hash.is_zero() {
        tracing::info!(
            "Validating specification with hash {} for campaign with id {}",
            indexed_campaign.specification_hash,
            indexed_campaign.id
        );

        specification = Some(unwrap_or_mark_as_invalid!(
            resolve_specification(s3, indexed_campaign.specification_hash)
                .in_current_span()
                .await,
            indexed_campaign,
            "The campaign with id {} has an invalid specification, marking it as invalid: {:?}",
            indexed_campaign.id
        ));

        if let Err(err) = data_manager_client
            .persist_hash(indexed_campaign.specification_hash)
            .in_current_span()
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
            kind,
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
        .in_current_span()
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
            kind: CampaignKind::AmmPoolLiquidity,
        },
        target: None,
        distributables: campaign.distributables.into(),
        specification: None,
    }
}

#[derive(Error, Debug)]
pub enum ValidateLiquityV2CampaignTargetError {
    #[error("Could not decode data for campaign with id {0}: {1}")]
    DecodeData(B256, Bytes, #[source] alloy::sol_types::Error),
    #[error("Could not decode brand for campaign with id {0}")]
    DecodeBrand(B256, #[source] Utf8Error),
    #[error("Zero address collateral provided for campaign with id {0}")]
    ZeroAddressCollateral(B256),
    #[error("Could not resolve collateral {0} for Liquity v2 brand {1}")]
    ResolveCollateral(Address, String, #[source] ResolveError),
}

async fn validate_liquity_v2_campaign(
    chain_id: i32,
    resolver: Arc<ResolverClient>,
    indexed_campaign: &IndexedSubgraphCampaign,
) -> Result<IndexedLiquityV2Target, ValidateLiquityV2CampaignTargetError> {
    let data = LiquityV2Data::abi_decode_params(&indexed_campaign.data, true).map_err(|err| {
        ValidateLiquityV2CampaignTargetError::DecodeData(
            indexed_campaign.id,
            indexed_campaign.data.clone(),
            err,
        )
    })?;

    let brand: String = str::from_utf8(&data.brand.0)
        .map_err(|err| ValidateLiquityV2CampaignTargetError::DecodeBrand(indexed_campaign.id, err))?
        .trim_end_matches('\0')
        .into();

    if data.collateral == Address::ZERO {
        return Err(ValidateLiquityV2CampaignTargetError::ZeroAddressCollateral(
            indexed_campaign.id,
        ));
    }

    let mut collaterals = HashSet::new();
    collaterals.insert(data.collateral);

    resolver
        .resolve_liquity_v2_collaterals_in_chain_for_brand(chain_id, brand.clone(), collaterals)
        .in_current_span()
        .await
        .map_err(|err| {
            ValidateLiquityV2CampaignTargetError::ResolveCollateral(
                data.collateral,
                brand.clone(),
                err,
            )
        })?;

    Ok(IndexedLiquityV2Target {
        brand,
        collateral_address: data.collateral,
    })
}
