use core::str;
use std::{collections::HashSet, sync::Arc};

use alloy::{
    primitives::{Address, B256},
    sol_types::SolType,
};
use anyhow::Context;
use metrom_commons::{
    subgraphs::metrom::IndexedSubgraphCampaign,
    types::{amm_pool_id::AmmPoolId, campaign_kind::CampaignKind, specification::Specification},
};
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

use crate::{
    db::indexing::{
        IndexedAmmPool, IndexedAmpedLiquidityTarget, IndexedCampaign, IndexedLiquityV2Target,
        IndexedTarget, IndexingBundle,
    },
    specification::SpecificationExt,
};

#[cfg_attr(test, mockall_double::double)]
use crate::{data_manager::DataManagerClient, s3::S3Client};

alloy::sol! {
    struct AddressAmmPoolLiquidityData {
        address pool_id;
    }

    struct Bytes32AmmPoolLiquidityData {
        bytes32 pool_id;
    }

    struct LiquityV2Data {
        bytes32 brand;
        address collateral;
    }

    struct AmpedData {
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
    resolver_client: Arc<ResolverClient>,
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

    let target = match kind {
        CampaignKind::AmmPoolLiquidity => {
            let pool_id = if let Ok(res) = AddressAmmPoolLiquidityData::abi_decode_validate(&indexed_campaign.data) {
                AmmPoolId::Address(res.pool_id)
            } else if let Ok(res) = Bytes32AmmPoolLiquidityData::abi_decode_validate(&indexed_campaign.data) {
                AmmPoolId::B256(res.pool_id)
            } else {
                tracing::error!("Could not decode AMM pool liquidity on-chain data {}, marking the campaign as invalid", indexed_campaign.data);
                return mark_indexed_campaign_invalid(indexed_campaign);
            };

            let resolved_pool = unwrap_or_mark_as_invalid!(
                resolver_client.resolve_amm_pool_without_tvl(chain_id, pool_id).in_current_span().await,
                indexed_campaign,
                "Could not resolve pool with id {} for campaign with id {}, marking the campaign as invalid: {:?}",
                pool_id,
                indexed_campaign.id
            );

            if let Some(specification) = specification.as_ref() {
                if specification.weighting.is_some() && !resolved_pool.supports_weighting() {
                    tracing::error!(
                        "Targeted pool {} does not support weighting, but a weighting config was in the specification, marking the campaign as invalid",
                        resolved_pool.amm
                    );
                    return mark_indexed_campaign_invalid(indexed_campaign);
                }
            }

            IndexedTarget::AmmPoolLiquidity(IndexedAmmPool {
                id: pool_id,
                dex: resolved_pool.dex,
                amm: resolved_pool.amm,
            })
        }
        CampaignKind::LiquityV2Debt => IndexedTarget::LiquityV2Debt(unwrap_or_mark_as_invalid!(
            validate_liquity_v2_campaign(chain_id, resolver_client, &indexed_campaign).in_current_span().await,
            indexed_campaign,
            "Could not validate Liquity v2 debt campaign with id {}, marking the campaign as invalid: {:?}",
            indexed_campaign.id
        )),
        CampaignKind::LiquityV2StabilityPool => IndexedTarget::LiquityV2StabilityPool(unwrap_or_mark_as_invalid!(
            validate_liquity_v2_campaign(chain_id, resolver_client, &indexed_campaign).in_current_span().await,
            indexed_campaign,
            "Could not resolve Liquity v2 stability pool campaign with id {}, marking the campaign as invalid: {:?}",
            indexed_campaign.id
        )),
        CampaignKind::AmpedLiquidity => IndexedTarget::AmpedLiquidity(unwrap_or_mark_as_invalid!(
            validate_amped_campaign(chain_id, resolver_client, &indexed_campaign).in_current_span().await,
            indexed_campaign,
            "Could not resolve Amped liquidity campaign with id {}, marking the campaign as invalid: {:?}",
            indexed_campaign.id
        )),
    };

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

async fn validate_liquity_v2_campaign(
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    indexed_campaign: &IndexedSubgraphCampaign,
) -> anyhow::Result<IndexedLiquityV2Target> {
    let data = LiquityV2Data::abi_decode_params_validate(&indexed_campaign.data)
        .context("Could not decode data")?;

    let brand: String = str::from_utf8(&data.brand.0)?.trim_end_matches('\0').into();

    if data.collateral == Address::ZERO {
        anyhow::bail!(
            "Zero address collateral for campaign with id {}",
            indexed_campaign.id
        )
    }

    let mut collaterals = HashSet::new();
    collaterals.insert(data.collateral);

    resolver_client
        .resolve_liquity_v2_collaterals_in_chain_for_brand(chain_id, brand.clone(), collaterals)
        .in_current_span()
        .await
        .with_context(|| {
            format!(
                "Could not resolve collateral for address {}",
                data.collateral
            )
        })?;

    Ok(IndexedLiquityV2Target {
        brand,
        collateral_address: data.collateral,
    })
}

async fn validate_amped_campaign(
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    indexed_campaign: &IndexedSubgraphCampaign,
) -> anyhow::Result<IndexedAmpedLiquidityTarget> {
    let data = AmpedData::abi_decode_params_validate(&indexed_campaign.data)
        .context("Could not decode data")?;

    if data.collateral == Address::ZERO {
        anyhow::bail!(
            "Zero address collateral for campaign with id {}",
            indexed_campaign.id
        )
    }

    let valid_collaterals = resolver_client
        .resolve_all_amped_collaterals_in_chain(chain_id)
        .in_current_span()
        .await
        .with_context(|| {
            format!(
                "Could not resolve Amped collaterals in chain with id {}",
                chain_id
            )
        })?;

    if !valid_collaterals.contains_key(&data.collateral) {
        anyhow::bail!(
            "Unsupported collateral {} given, supported values are: {}",
            data.collateral,
            valid_collaterals
                .into_keys()
                .map(|address| address.to_string())
                .collect::<Vec<String>>()
                .join(", ")
        )
    }

    Ok(IndexedAmpedLiquidityTarget {
        collateral_address: data.collateral,
    })
}

#[cfg(test)]
mod test {
    use alloy::{hex::FromHex, primitives::Bytes};

    use super::*;

    #[test]
    pub fn test_decode_pool_id_from_abi_data() {
        let data =
            Bytes::from_hex("0x6e19ab36dcf5dfd9c7db735f8669ef201c3f035d11259c46f8cd04376bf98113")
                .unwrap();

        assert!(AddressAmmPoolLiquidityData::abi_decode_params_validate(&data).is_err());
        assert_eq!(
            Bytes32AmmPoolLiquidityData::abi_decode_params_validate(&data)
                .unwrap()
                .pool_id
                .0,
            B256::from_hex("0x6e19ab36dcf5dfd9c7db735f8669ef201c3f035d11259c46f8cd04376bf98113")
                .unwrap()
                .0
        );
    }
}
