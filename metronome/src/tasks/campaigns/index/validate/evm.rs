use core::str;
use std::{collections::HashSet, sync::Arc};

use alloy::{primitives::Bytes, sol_types::SolType};
use anyhow::Context;
use metrom_commons::types::{
    address::Address, amm::Amm, amm_pool_id::AmmPoolId,
    amm_pool_liquidity_type::AmmPoolLiquidityType, campaign_kind::CampaignKind,
    chain_type::ChainType, specification::Specification,
};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

use crate::{
    db::indexing::{
        IndexedAaveV3BridgeAndSupplyTarget, IndexedAaveV3Target, IndexedAmmPool,
        IndexedGmxV1Target, IndexedHoldFungibleAssetTarget, IndexedLiquityV2Target, IndexedTarget,
    },
    tasks::campaigns::index::validate::commons::{
        validate_aave_v3_bridge_and_supply_data, validate_aave_v3_data,
        validate_hold_fungible_asset_data,
    },
};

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

    struct GmxV1Data {
        bytes32 brand;
    }

    struct AaveV3Data {
        bytes32 brand;
        address market;
        address collateral;
    }

    struct AaveV3BridgeAndSupplyData {
        bytes32 bridge_brand;
        bytes32 aave_v3_brand;
        address aave_v3_market;
        address aave_v3_collateral;
        uint32 boosting_factor;
    }

    struct HoldFungibleAssetData {
        address asset_address;
        address[] staking_asset_addresses;
    }
}

pub async fn extract_target(
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    chain_id: i32,
    specification: Option<&Specification>,
    data: &Bytes,
    kind: CampaignKind,
) -> anyhow::Result<IndexedTarget> {
    Ok(match kind {
        CampaignKind::AmmPoolLiquidity => IndexedTarget::AmmPoolLiquidity(
            validate_amm_pool_liquidity_campaign(
                chain_id,
                resolver_client.clone(),
                specification,
                data,
            )
            .in_current_span()
            .await
            .context("Could not validate AMM pool liquidity campaign")?,
        ),
        CampaignKind::LiquityV2Debt => IndexedTarget::LiquityV2Debt(
            validate_liquity_v2_campaign(chain_id, resolver_client, data)
                .in_current_span()
                .await
                .context("Could not validate Liquity v2 debt campaign")?,
        ),
        CampaignKind::LiquityV2StabilityPool => IndexedTarget::LiquityV2StabilityPool(
            validate_liquity_v2_campaign(chain_id, resolver_client, data)
                .in_current_span()
                .await
                .context("Could not validate Liquity v2 stability pool campaign")?,
        ),
        CampaignKind::GmxV1Liquidity => IndexedTarget::GmxV1Liquidity(
            validate_gmx_v1_campaign(chain_id, resolver_client, data)
                .in_current_span()
                .await
                .context("Could not validate GMX v1 liquidity campaign")?,
        ),
        CampaignKind::Test => IndexedTarget::Empty,
        CampaignKind::AaveV3Supply => IndexedTarget::AaveV3Supply(
            validate_aave_v3_campaign(chain_id, resolver_client, data)
                .in_current_span()
                .await
                .context("Could not validate Aave v3 supply campaign")?,
        ),
        CampaignKind::AaveV3Borrow => IndexedTarget::AaveV3Borrow(
            validate_aave_v3_campaign(chain_id, resolver_client, data)
                .in_current_span()
                .await
                .context("Could not validate Aave v3 debt campaign")?,
        ),
        CampaignKind::AaveV3NetSupply => IndexedTarget::AaveV3NetSupply(
            validate_aave_v3_campaign(chain_id, resolver_client, data)
                .in_current_span()
                .await
                .context("Could not validate Aave v3 net supply campaign")?,
        ),
        CampaignKind::AaveV3BridgeAndSupply => IndexedTarget::AaveV3BridgeAndSupply(
            validate_aave_v3_bridge_and_supply_campaign(
                chain_id,
                data_sources_registry,
                resolver_client,
                data,
            )
            .in_current_span()
            .await
            .context("Could not validate Aave v3 net supply campaign")?,
        ),
        CampaignKind::JumperWhitelistedAmmPoolLiquidity => {
            IndexedTarget::JumperWhitelistedAmmPoolLiquidity(
                validate_amm_pool_liquidity_campaign(
                    chain_id,
                    resolver_client.clone(),
                    specification,
                    data,
                )
                .in_current_span()
                .await
                .context("Could not validate Jumper whitelisted AMM pool liquidity campaign")?,
            )
        }
        CampaignKind::HoldFungibleAsset => IndexedTarget::HoldFungibleAsset(
            validate_hold_fungible_asset_campaign(
                chain_id,
                data_sources_registry.clone(),
                resolver_client.clone(),
                data,
            )
            .in_current_span()
            .await
            .context("Could not validate hold fungible asset campaign")?,
        ),
    })
}

async fn validate_amm_pool_liquidity_campaign(
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    specification: Option<&Specification>,
    data: &Bytes,
) -> anyhow::Result<IndexedAmmPool> {
    let pool_id: AmmPoolId = if let Ok(res) = AddressAmmPoolLiquidityData::abi_decode_validate(data)
    {
        let pool_id: Address = res.pool_id.into();
        pool_id.into()
    } else if let Ok(res) = Bytes32AmmPoolLiquidityData::abi_decode_validate(data) {
        res.pool_id.into()
    } else {
        anyhow::bail!(
            "Could not decode AMM pool liquidity on-chain data {data}, marking the campaign as invalid"
        );
    };

    let resolved_pool = resolver_client
        .resolve_amm_pool_without_tvl(ChainType::Evm, chain_id, pool_id)
        .in_current_span()
        .await
        .with_context(|| format!("Could not resolve pool with id {pool_id}"))?;

    if let Some(specification) = specification.as_ref()
        && specification.weighting.is_some()
    {
        let supports_weighting = match resolved_pool.amm {
            Amm::AlgebraIntegral | Amm::UniswapV3 | Amm::PancakeV3 | Amm::Izumi | Amm::Croc => true,
            Amm::Velodrome | Amm::Nuri => {
                resolved_pool.liquidity_type == AmmPoolLiquidityType::Concentrated
            }
            Amm::Carbon | Amm::Curve => false,
        };

        if !supports_weighting {
            anyhow::bail!(
                "Targeted pool {} does not support weighting, but a weighting config was in the specification",
                resolved_pool.amm
            );
        }
    }

    Ok(IndexedAmmPool {
        id: pool_id,
        dex: resolved_pool.dex,
        amm: resolved_pool.amm,
    })
}

async fn validate_liquity_v2_campaign(
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<IndexedLiquityV2Target> {
    let data = LiquityV2Data::abi_decode_params_validate(data).context("Could not decode data")?;

    let brand: String = str::from_utf8(&data.brand.0)?.trim_end_matches('\0').into();

    let collateral_address: Address = data.collateral.into();
    if collateral_address.is_zero() {
        anyhow::bail!("Zero address collateral")
    }

    let mut collaterals = HashSet::new();
    collaterals.insert(collateral_address);

    resolver_client
        .resolve_liquity_v2_collaterals_in_chain_for_brand(
            ChainType::Evm,
            chain_id,
            brand.clone(),
            collaterals,
        )
        .in_current_span()
        .await
        .with_context(|| {
            format!("Could not resolve collateral for address {collateral_address}")
        })?;

    Ok(IndexedLiquityV2Target {
        brand,
        collateral_address,
    })
}

async fn validate_gmx_v1_campaign(
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<IndexedGmxV1Target> {
    let data = GmxV1Data::abi_decode_params_validate(data).context("Could not decode data")?;

    let brand: String = str::from_utf8(&data.brand.0)?.trim_end_matches('\0').into();

    let mut brands = HashSet::new();
    brands.insert(brand.clone());

    resolver_client
        .resolve_all_gmx_v1_collaterals_in_chain(ChainType::Evm, chain_id, brands)
        .in_current_span()
        .await
        .with_context(|| format!("Could not resolve GMX v1 brand {brand}"))?;

    Ok(IndexedGmxV1Target { brand })
}

async fn validate_aave_v3_campaign(
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<IndexedAaveV3Target> {
    let data = AaveV3Data::abi_decode_params_validate(data).context("Could not decode data")?;

    validate_aave_v3_data(
        ChainType::Evm,
        chain_id,
        resolver_client,
        str::from_utf8(&data.brand.0)
            .context("Could not decode brand from raw bytes to UTF-8")?
            .trim_end_matches('\0')
            .into(),
        data.market.into(),
        data.collateral.into(),
    )
    .await
    .context("Could not validate Aave v3 data")
}

async fn validate_aave_v3_bridge_and_supply_campaign(
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<IndexedAaveV3BridgeAndSupplyTarget> {
    let data = AaveV3BridgeAndSupplyData::abi_decode_params_validate(data)
        .context("Could not decode data")?;

    let aave_v3_data = validate_aave_v3_data(
        ChainType::Evm,
        chain_id,
        resolver_client.clone(),
        str::from_utf8(&data.aave_v3_brand.0)
            .context("Could not decode Aave v3 brand from raw bytes to UTF-8")?
            .trim_end_matches('\0')
            .into(),
        data.aave_v3_market.into(),
        data.aave_v3_collateral.into(),
    )
    .await
    .context("Could not validate Aave v3 data")?;

    validate_aave_v3_bridge_and_supply_data(
        ChainType::Evm,
        chain_id,
        data_sources_registry,
        str::from_utf8(&data.bridge_brand.0)
            .context("Could not decode bridge brand from raw bytes to UTF-8")?
            .trim_end_matches('\0')
            .into(),
        data.boosting_factor.try_into().with_context(|| {
            format!(
                "Could not convert primitive boosting factor {} to u256",
                data.boosting_factor
            )
        })?,
        aave_v3_data,
    )
    .await
    .context("Could not validate Aave v3 bridge and supply data")
}

async fn validate_hold_fungible_asset_campaign(
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<IndexedHoldFungibleAssetTarget> {
    let data =
        HoldFungibleAssetData::abi_decode_params_validate(data).context("Could not decode data")?;

    validate_hold_fungible_asset_data(
        ChainType::Evm,
        chain_id,
        data_sources_registry.clone(),
        resolver_client.clone(),
        data.asset_address.into(),
        data.staking_asset_addresses
            .into_iter()
            .map(|address| address.into())
            .collect(),
    )
    .await
    .context("Could not validate hold fungible asset data")
}

#[cfg(test)]
mod test {
    use alloy::{
        hex::FromHex,
        primitives::{B256, Bytes},
    };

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
