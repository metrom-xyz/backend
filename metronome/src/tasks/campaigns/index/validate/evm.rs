use core::str;
use std::{collections::HashSet, sync::Arc};

use alloy::{primitives::Bytes, sol_types::SolType};
use anyhow::Context;
use metrom_commons::types::{
    address::Address,
    amm_pool_id::AmmPoolId,
    campaign_kind::CampaignKind,
    campaign_target::{
        AaveV3BridgeAndSupplyTarget, AaveV3NetSupplyTarget, AaveV3Target, AmmPoolLiquidityTarget,
        CampaignTarget, EmptyTarget, GmxV1Target, HoldFungibleAssetTarget, LiquityV2Target,
        OdysseyTarget,
    },
    chain_type::ChainType,
    specification::Specification,
};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;

use crate::tasks::campaigns::index::validate::commons::{
    validate_aave_v3_bridge_and_supply_data, validate_aave_v3_data,
    validate_amm_pool_liquidity_data, validate_hold_fungible_asset_target, validate_odyssey_target,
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

    struct AaveV3NetSupplyData {
        bytes32 brand;
        address market;
        address collateral;
        address[] blacklisted_cross_borrow_collaterals;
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
    }

    struct OdysseyData {
        bytes32 brand;
        int32 strategy_id;
        address asset_address;
    }
}

pub async fn extract_target(
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    chain_id: i32,
    specification: Option<&Specification>,
    data: &Bytes,
    kind: CampaignKind,
) -> anyhow::Result<CampaignTarget> {
    Ok(match kind {
        CampaignKind::AmmPoolLiquidity => CampaignTarget::AmmPoolLiquidity(
            validate_amm_pool_liquidity_campaign(
                chain_id,
                resolver_client.clone(),
                specification,
                data,
            )
            .await
            .context("Could not validate AMM pool liquidity campaign")?,
        ),
        CampaignKind::LiquityV2Debt => CampaignTarget::LiquityV2Debt(
            validate_liquity_v2_campaign(chain_id, resolver_client, data)
                .await
                .context("Could not validate Liquity v2 debt campaign")?,
        ),
        CampaignKind::LiquityV2StabilityPool => CampaignTarget::LiquityV2StabilityPool(
            validate_liquity_v2_campaign(chain_id, resolver_client, data)
                .await
                .context("Could not validate Liquity v2 stability pool campaign")?,
        ),
        CampaignKind::GmxV1Liquidity => CampaignTarget::GmxV1Liquidity(
            validate_gmx_v1_campaign(chain_id, resolver_client, data)
                .await
                .context("Could not validate GMX v1 liquidity campaign")?,
        ),
        CampaignKind::Test => CampaignTarget::Empty(EmptyTarget {}),
        CampaignKind::AaveV3Supply => CampaignTarget::AaveV3Supply(
            validate_base_aave_v3_campaign(chain_id, resolver_client, data)
                .await
                .context("Could not validate Aave v3 supply campaign")?,
        ),
        CampaignKind::AaveV3Borrow => CampaignTarget::AaveV3Borrow(
            validate_base_aave_v3_campaign(chain_id, resolver_client, data)
                .await
                .context("Could not validate Aave v3 debt campaign")?,
        ),
        CampaignKind::AaveV3NetSupply => CampaignTarget::AaveV3NetSupply(
            validate_net_supply_aave_v3_campaign(chain_id, resolver_client, data)
                .await
                .context("Could not validate Aave v3 net supply campaign")?,
        ),
        CampaignKind::AaveV3BridgeAndSupply => CampaignTarget::AaveV3BridgeAndSupply(
            validate_aave_v3_bridge_and_supply_campaign(
                chain_id,
                data_sources_registry,
                resolver_client,
                data,
            )
            .await
            .context("Could not validate Aave v3 net supply campaign")?,
        ),
        CampaignKind::JumperWhitelistedAmmPoolLiquidity => {
            CampaignTarget::JumperWhitelistedAmmPoolLiquidity(
                validate_amm_pool_liquidity_campaign(
                    chain_id,
                    resolver_client.clone(),
                    specification,
                    data,
                )
                .await
                .context("Could not validate Jumper whitelisted AMM pool liquidity campaign")?,
            )
        }
        CampaignKind::HoldFungibleAsset => CampaignTarget::HoldFungibleAsset(
            validate_hold_fungible_asset_campaign(
                chain_id,
                data_sources_registry.clone(),
                resolver_client.clone(),
                data,
            )
            .await
            .context("Could not validate hold fungible asset campaign")?,
        ),
        CampaignKind::Odyssey => CampaignTarget::Odyssey(
            validate_odyssey_campaign(
                chain_id,
                data_sources_registry.clone(),
                resolver_client.clone(),
                data,
            )
            .await
            .context("Could not validate Odyssey campaign")?,
        ),
    })
}

async fn validate_amm_pool_liquidity_campaign(
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    specification: Option<&Specification>,
    data: &Bytes,
) -> anyhow::Result<AmmPoolLiquidityTarget> {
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

    validate_amm_pool_liquidity_data(
        ChainType::Evm,
        chain_id,
        resolver_client,
        specification,
        pool_id,
    )
    .await
    .context("Could not validate AMM pool liquidity data")
}

async fn validate_liquity_v2_campaign(
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<LiquityV2Target> {
    let data = LiquityV2Data::abi_decode_params_validate(data).context("Could not decode data")?;

    let brand: String = str::from_utf8(&data.brand.0)?.trim_end_matches('\0').into();

    let collateral: Address = data.collateral.into();
    if collateral.is_zero() {
        anyhow::bail!("Zero address collateral")
    }

    let mut collaterals = HashSet::new();
    collaterals.insert(collateral);

    resolver_client
        .resolve_liquity_v2_collaterals_in_chain_for_brand(
            ChainType::Evm,
            chain_id,
            brand.clone(),
            collaterals,
        )
        .await
        .with_context(|| format!("Could not resolve collateral for address {collateral}"))?;

    Ok(LiquityV2Target { brand, collateral })
}

async fn validate_gmx_v1_campaign(
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<GmxV1Target> {
    let data = GmxV1Data::abi_decode_params_validate(data).context("Could not decode data")?;

    let brand: String = str::from_utf8(&data.brand.0)?.trim_end_matches('\0').into();

    let mut brands = HashSet::new();
    brands.insert(brand.clone());

    resolver_client
        .resolve_all_gmx_v1_collaterals_in_chain(ChainType::Evm, chain_id, brands)
        .await
        .with_context(|| format!("Could not resolve GMX v1 brand {brand}"))?;

    Ok(GmxV1Target { brand })
}

async fn validate_base_aave_v3_campaign(
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<AaveV3Target> {
    let data = AaveV3Data::abi_decode_params_validate(data).context("Could not decode data")?;

    let target = AaveV3Target {
        brand: str::from_utf8(&data.brand.0)
            .context("Could not decode brand from raw bytes to UTF-8")?
            .trim_end_matches('\0')
            .into(),
        market: data.market.into(),
        collateral: data.collateral.into(),
    };

    validate_aave_v3_data(
        ChainType::Evm,
        chain_id,
        resolver_client,
        target.brand.clone(),
        target.market,
        vec![target.collateral],
    )
    .await
    .context("Could not validate Aave v3 data")?;

    Ok(target)
}

async fn validate_net_supply_aave_v3_campaign(
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<AaveV3NetSupplyTarget> {
    let data =
        AaveV3NetSupplyData::abi_decode_params_validate(data).context("Could not decode data")?;

    let target = AaveV3NetSupplyTarget {
        brand: str::from_utf8(&data.brand.0)
            .context("Could not decode brand from raw bytes to UTF-8")?
            .trim_end_matches('\0')
            .into(),
        market: data.market.into(),
        collateral: data.collateral.into(),
        blacklisted_cross_borrow_collaterals: data
            .blacklisted_cross_borrow_collaterals
            .into_iter()
            .map(|address| address.into())
            .collect(),
    };

    let mut collaterals = vec![target.collateral];
    collaterals.extend(target.blacklisted_cross_borrow_collaterals.clone());

    validate_aave_v3_data(
        ChainType::Evm,
        chain_id,
        resolver_client,
        target.brand.clone(),
        target.market,
        collaterals,
    )
    .await
    .context("Could not validate Aave v3 data")?;

    Ok(target)
}

async fn validate_aave_v3_bridge_and_supply_campaign(
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<AaveV3BridgeAndSupplyTarget> {
    let data = AaveV3BridgeAndSupplyData::abi_decode_params_validate(data)
        .context("Could not decode data")?;

    let target = AaveV3BridgeAndSupplyTarget {
        bridge_brand: str::from_utf8(&data.bridge_brand.0)
            .context("Could not decode brand from raw bytes to UTF-8")?
            .trim_end_matches('\0')
            .into(),
        aave_v3_brand: str::from_utf8(&data.aave_v3_brand.0)
            .context("Could not decode brand from raw bytes to UTF-8")?
            .trim_end_matches('\0')
            .into(),
        aave_v3_market: data.aave_v3_market.into(),
        aave_v3_collateral: data.aave_v3_collateral.into(),
        boosting_factor: Some(data.boosting_factor.try_into().with_context(|| {
            format!(
                "Could not convert primitive boosting factor {} to u256",
                data.boosting_factor
            )
        })?),
    };

    validate_aave_v3_data(
        ChainType::Evm,
        chain_id,
        resolver_client.clone(),
        target.aave_v3_brand.clone(),
        target.aave_v3_market,
        vec![target.aave_v3_collateral],
    )
    .await
    .context("Could not validate Aave v3 data")?;

    validate_aave_v3_bridge_and_supply_data(
        ChainType::Evm,
        chain_id,
        data_sources_registry,
        &target,
    )
    .await
    .context("Could not validate Aave v3 bridge and supply data")?;

    Ok(target)
}

async fn validate_hold_fungible_asset_campaign(
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<HoldFungibleAssetTarget> {
    let data =
        HoldFungibleAssetData::abi_decode_params_validate(data).context("Could not decode data")?;

    validate_hold_fungible_asset_target(
        ChainType::Evm,
        chain_id,
        data_sources_registry.clone(),
        resolver_client.clone(),
        data.asset_address.into(),
    )
    .await
    .context("Could not validate hold fungible asset data")
}

async fn validate_odyssey_campaign(
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<OdysseyTarget> {
    let data = OdysseyData::abi_decode_params_validate(data).context("Could not decode data")?;

    validate_odyssey_target(
        ChainType::Evm,
        chain_id,
        data_sources_registry.clone(),
        resolver_client.clone(),
        str::from_utf8(&data.brand.0)
            .context("Could not decode brand from raw bytes to UTF-8")?
            .trim_end_matches('\0')
            .into(),
        data.strategy_id,
        data.asset_address.into(),
    )
    .await
    .context("Could not validate Odyssey data")
}

#[cfg(test)]
mod test {
    use alloy::{
        hex::FromHex,
        primitives::{B256, Bytes},
    };

    use super::*;

    #[test]
    pub fn test_decode_pool_id_from_abi_target() {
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
