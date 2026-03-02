use std::sync::Arc;

use alloy::primitives::Bytes;
use anyhow::Context;
use bcs::from_bytes;
use metrom_commons::types::{
    address::Address,
    amm_pool_id::AmmPoolId,
    campaign_kind::CampaignKind,
    campaign_target::{
        AaveV3BridgeAndSupplyTarget, AaveV3NetSupplyTarget, AaveV3Target, AmmPoolLiquidityTarget,
        CampaignTarget, EmptyTarget, HoldFungibleAssetTarget,
    },
    chain_type::ChainType,
    specification::Specification,
};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;
use serde::Deserialize;

use crate::tasks::campaigns::index::validate::commons::{
    validate_aave_v3_bridge_and_supply_data, validate_aave_v3_data,
    validate_amm_pool_liquidity_data, validate_hold_fungible_asset_target,
};

pub async fn extract_target(
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    chain_id: i32,
    specification: Option<&Specification>,
    data: &Bytes,
    kind: CampaignKind,
) -> anyhow::Result<CampaignTarget> {
    Ok(match kind {
        CampaignKind::LiquityV2Debt
        | CampaignKind::LiquityV2StabilityPool
        | CampaignKind::GmxV1Liquidity
        | CampaignKind::JumperWhitelistedAmmPoolLiquidity
        | CampaignKind::Odyssey => {
            anyhow::bail!("Target decoding for campaign with type {kind} is not supported on Aptos")
        }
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
            .context("Could not validate Aave v3 bridge and supply campaign")?,
        ),
        CampaignKind::HoldFungibleAsset => CampaignTarget::HoldFungibleAsset(
            validate_hold_fungible_asset_campaign(
                chain_id,
                data_sources_registry,
                resolver_client,
                data,
            )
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
) -> anyhow::Result<AmmPoolLiquidityTarget> {
    let pool_id = bcs_decode_amm_pool_id(data).context("Could not decode AMM pool id")?;

    validate_amm_pool_liquidity_data(
        ChainType::Aptos,
        chain_id,
        resolver_client,
        specification,
        pool_id,
    )
    .await
    .context("Could not validate AMM pool liquidity data")
}

fn bcs_decode_amm_pool_id(data: &Bytes) -> anyhow::Result<AmmPoolId> {
    #[derive(Deserialize)]
    struct RawAmmPoolLiquidityData {
        pool_id: [u8; 32],
    }

    let data: RawAmmPoolLiquidityData = from_bytes(&data.0).context("Could not decode data")?;

    Ok(Address::B256(data.pool_id.into()).into())
}

async fn validate_base_aave_v3_campaign(
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<AaveV3Target> {
    let target = bcs_decode_base_aave_v3_target(data)?;

    validate_aave_v3_data(
        ChainType::Aptos,
        chain_id,
        resolver_client,
        target.brand.clone(),
        target.market,
        vec![target.collateral],
    )
    .await
    .context("Could not validate base Aave v3 data")?;

    Ok(target)
}

fn bcs_decode_base_aave_v3_target(data: &Bytes) -> anyhow::Result<AaveV3Target> {
    #[derive(Deserialize)]
    struct RawAaveV3Data {
        brand: String,
        market: [u8; 32],
        collateral: [u8; 32],
    }

    let data: RawAaveV3Data = from_bytes(&data.0).context("Could not decode data")?;

    Ok(AaveV3Target {
        brand: data.brand,
        market: Address::B256(data.market.into()),
        collateral: Address::B256(data.collateral.into()),
    })
}

async fn validate_net_supply_aave_v3_campaign(
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<AaveV3NetSupplyTarget> {
    let target = bcs_decode_net_supply_aave_v3_target(data)?;

    let mut collaterals = vec![target.collateral];
    collaterals.extend(target.blacklisted_cross_borrow_collaterals.clone());

    validate_aave_v3_data(
        ChainType::Aptos,
        chain_id,
        resolver_client.clone(),
        target.brand.clone(),
        target.market,
        collaterals,
    )
    .await
    .context("Could not validate net supply Aave v3 data")?;

    Ok(target)
}

fn bcs_decode_net_supply_aave_v3_target(data: &Bytes) -> anyhow::Result<AaveV3NetSupplyTarget> {
    #[derive(Deserialize)]
    struct RawAaveV3Data {
        brand: String,
        market: [u8; 32],
        collateral: [u8; 32],
        blacklisted_cross_borrow_collaterals: Vec<[u8; 32]>,
    }

    let data: RawAaveV3Data = from_bytes(&data.0).context("Could not decode data")?;

    Ok(AaveV3NetSupplyTarget {
        brand: data.brand,
        market: Address::B256(data.market.into()),
        collateral: Address::B256(data.collateral.into()),
        blacklisted_cross_borrow_collaterals: data
            .blacklisted_cross_borrow_collaterals
            .into_iter()
            .map(|collateral| Address::B256(collateral.into()))
            .collect(),
    })
}

async fn validate_aave_v3_bridge_and_supply_campaign(
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<AaveV3BridgeAndSupplyTarget> {
    let target = bcs_decode_aave_v3_bridge_and_supply_target(data)?;

    validate_aave_v3_data(
        ChainType::Aptos,
        chain_id,
        resolver_client.clone(),
        target.aave_v3_brand.clone(),
        target.aave_v3_market,
        vec![target.aave_v3_collateral],
    )
    .await
    .context("Could not validate Aave v3 data")?;

    validate_aave_v3_bridge_and_supply_data(
        ChainType::Aptos,
        chain_id,
        data_sources_registry,
        &target,
    )
    .await
    .context("Could not validate Aave v3 bridge and supply data")?;

    Ok(target)
}

fn bcs_decode_aave_v3_bridge_and_supply_target(
    data: &Bytes,
) -> anyhow::Result<AaveV3BridgeAndSupplyTarget> {
    #[derive(Deserialize)]
    struct RawAaveV3BridgeAndSupplyData {
        bridge_brand: String,
        aave_v3_brand: String,
        aave_v3_market: [u8; 32],
        aave_v3_collateral: [u8; 32],
        boosting_factor: u32,
    }

    let data: RawAaveV3BridgeAndSupplyData =
        from_bytes(&data.0).context("Could not decode data")?;

    Ok(AaveV3BridgeAndSupplyTarget {
        bridge_brand: data.bridge_brand,
        aave_v3_brand: data.aave_v3_brand,
        aave_v3_market: Address::B256(data.aave_v3_market.into()),
        aave_v3_collateral: Address::B256(data.aave_v3_collateral.into()),
        boosting_factor: Some(data.boosting_factor.try_into().with_context(|| {
            format!(
                "Could not convert primitive boosting factor {} to u256",
                data.boosting_factor
            )
        })?),
    })
}

async fn validate_hold_fungible_asset_campaign(
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<HoldFungibleAssetTarget> {
    let target = bcs_decode_hold_fungible_asset_target(data)?;

    validate_hold_fungible_asset_target(
        ChainType::Aptos,
        chain_id,
        data_sources_registry.clone(),
        resolver_client.clone(),
        target.asset,
    )
    .await
    .context("Could not validate hold fungible token data")
}

fn bcs_decode_hold_fungible_asset_target(data: &Bytes) -> anyhow::Result<HoldFungibleAssetTarget> {
    #[derive(Deserialize)]
    struct RawHoldFungibleAssetData {
        asset: [u8; 32],
    }

    let data: RawHoldFungibleAssetData = from_bytes(&data.0).context("Could not decode data")?;

    Ok(HoldFungibleAssetTarget {
        asset: Address::B256(data.asset.into()),
    })
}

#[cfg(test)]
mod test {
    use alloy::hex::FromHex;

    use super::*;

    #[test]
    fn test_base_aave_v3_target_decoding() {
        let data: Vec<u8> = Vec::from_hex("0x046161766500000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000002").unwrap();
        let data: Bytes = data.into();
        let target = bcs_decode_base_aave_v3_target(&data).unwrap();
        assert_eq!(target.brand, "aave");
        assert_eq!(
            target.market,
            "0x0000000000000000000000000000000000000000000000000000000000000001"
                .parse()
                .unwrap()
        );
        assert_eq!(
            target.collateral,
            "0x0000000000000000000000000000000000000000000000000000000000000002"
                .parse()
                .unwrap()
        );
    }

    #[test]
    fn test_hold_fungible_token_target_decoding() {
        let data: Vec<u8> =
            Vec::from_hex("0x0000000000000000000000000000000000000000000000000000000000000001")
                .unwrap();
        let data: Bytes = data.into();
        let target = bcs_decode_hold_fungible_asset_target(&data).unwrap();
        assert_eq!(
            target.asset,
            "0x0000000000000000000000000000000000000000000000000000000000000001"
                .parse()
                .unwrap()
        );
    }
}
