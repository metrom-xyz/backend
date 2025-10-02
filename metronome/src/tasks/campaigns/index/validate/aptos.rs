use std::sync::Arc;

use alloy::primitives::Bytes;
use anyhow::Context;
use bcs::from_bytes;
use metrom_commons::types::{address::Address, campaign_kind::CampaignKind, chain_type::ChainType};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;
use serde::Deserialize;
use tracing::Instrument;

use crate::{
    db::indexing::{
        IndexedAaveV3BridgeAndSupplyTarget, IndexedAaveV3Target, IndexedHoldFungibleAssetTarget,
        IndexedTarget,
    },
    tasks::campaigns::index::validate::commons::{
        validate_aave_v3_bridge_and_supply_data, validate_aave_v3_data,
        validate_hold_fungible_asset_data,
    },
};

pub async fn extract_target(
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    chain_id: i32,
    data: &Bytes,
    kind: CampaignKind,
) -> anyhow::Result<IndexedTarget> {
    Ok(match kind {
        CampaignKind::AmmPoolLiquidity
        | CampaignKind::LiquityV2Debt
        | CampaignKind::LiquityV2StabilityPool
        | CampaignKind::GmxV1Liquidity
        | CampaignKind::JumperWhitelistedAmmPoolLiquidity => {
            anyhow::bail!("Target decoding for campaign with type {kind} is not supported on Aptos")
        }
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
            .context("Could not validate Aave v3 bridge and supply campaign")?,
        ),
        CampaignKind::HoldFungibleAsset => IndexedTarget::HoldFungibleAsset(
            validate_hold_fungible_asset_campaign(
                chain_id,
                data_sources_registry,
                resolver_client,
                data,
            )
            .in_current_span()
            .await
            .context("Could not validate hold fungible asset campaign")?,
        ),
    })
}

async fn validate_aave_v3_campaign(
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<IndexedAaveV3Target> {
    let target = bcs_decode_aave_v3_data(data)?;

    validate_aave_v3_data(
        ChainType::Aptos,
        chain_id,
        resolver_client,
        target.brand,
        target.market_address,
        target.collateral_address,
    )
    .await
    .context("Could not validate Aave v3 data")
}

fn bcs_decode_aave_v3_data(data: &Bytes) -> anyhow::Result<IndexedAaveV3Target> {
    #[derive(Deserialize)]
    struct RawAaveV3Data {
        brand: String,
        market: [u8; 32],
        collateral: [u8; 32],
    }

    let data: RawAaveV3Data = from_bytes(&data.0).context("Could not decode data")?;

    Ok(IndexedAaveV3Target {
        brand: data.brand,
        market_address: Address::B256(data.market.into()),
        collateral_address: Address::B256(data.collateral.into()),
    })
}

async fn validate_aave_v3_bridge_and_supply_campaign(
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<IndexedAaveV3BridgeAndSupplyTarget> {
    let target = bcs_decode_aave_v3_bridge_and_supply_data(data)?;

    let aave_v3_data = validate_aave_v3_data(
        ChainType::Aptos,
        chain_id,
        resolver_client.clone(),
        target.aave_v3_brand,
        target.aave_v3_market_address,
        target.aave_v3_collateral_address,
    )
    .await
    .context("Could not validate Aave v3 data")?;

    validate_aave_v3_bridge_and_supply_data(
        ChainType::Aptos,
        chain_id,
        data_sources_registry,
        target.bridge_brand,
        target.boosting_factor,
        aave_v3_data,
    )
    .await
    .context("Could not validate Aave v3 bridge and supply data")
}

fn bcs_decode_aave_v3_bridge_and_supply_data(
    data: &Bytes,
) -> anyhow::Result<IndexedAaveV3BridgeAndSupplyTarget> {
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

    Ok(IndexedAaveV3BridgeAndSupplyTarget {
        bridge_brand: data.bridge_brand,
        aave_v3_brand: data.aave_v3_brand,
        aave_v3_market_address: Address::B256(data.aave_v3_market.into()),
        aave_v3_collateral_address: Address::B256(data.aave_v3_collateral.into()),
        boosting_factor: data.boosting_factor.try_into().with_context(|| {
            format!(
                "Could not convert primitive boosting factor {} to u256",
                data.boosting_factor
            )
        })?,
    })
}

async fn validate_hold_fungible_asset_campaign(
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    data: &Bytes,
) -> anyhow::Result<IndexedHoldFungibleAssetTarget> {
    let target = bcs_decode_hold_fungible_asset_data(data)?;

    validate_hold_fungible_asset_data(
        ChainType::Aptos,
        chain_id,
        data_sources_registry.clone(),
        resolver_client.clone(),
        target.asset_address,
        target.staking_asset_addresses,
    )
    .await
    .context("Could not validate hold fungible token data")
}

fn bcs_decode_hold_fungible_asset_data(
    data: &Bytes,
) -> anyhow::Result<IndexedHoldFungibleAssetTarget> {
    #[derive(Deserialize)]
    struct RawHoldFungibleAssetData {
        asset_address: [u8; 32],
        staking_asset_addresses: Vec<[u8; 32]>,
    }

    let data: RawHoldFungibleAssetData = from_bytes(&data.0).context("Could not decode data")?;

    Ok(IndexedHoldFungibleAssetTarget {
        asset_address: Address::B256(data.asset_address.into()),
        staking_asset_addresses: data
            .staking_asset_addresses
            .into_iter()
            .map(|address| Address::B256(address.into()))
            .collect(),
    })
}

#[cfg(test)]
mod test {
    use alloy::hex::FromHex;

    use super::*;

    #[test]
    fn test_aave_v3_data_decoding() {
        let data: Vec<u8> = Vec::from_hex("0x046161766500000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000000000000000000000000000000000000002").unwrap();
        let data: Bytes = data.into();
        let target = bcs_decode_aave_v3_data(&data).unwrap();
        assert_eq!(target.brand, "aave");
        assert_eq!(
            target.market_address,
            "0x0000000000000000000000000000000000000000000000000000000000000001"
                .parse()
                .unwrap()
        );
        assert_eq!(
            target.collateral_address,
            "0x0000000000000000000000000000000000000000000000000000000000000002"
                .parse()
                .unwrap()
        );
    }

    #[test]
    fn test_hold_fungible_token_data_decoding() {
        let data: Vec<u8> = Vec::from_hex("0x00000000000000000000000000000000000000000000000000000000000000010200000000000000000000000000000000000000000000000000000000000000020000000000000000000000000000000000000000000000000000000000000003").unwrap();
        let data: Bytes = data.into();
        let target = bcs_decode_hold_fungible_asset_data(&data).unwrap();
        assert_eq!(
            target.asset_address,
            "0x0000000000000000000000000000000000000000000000000000000000000001"
                .parse()
                .unwrap()
        );
        assert_eq!(
            target.staking_asset_addresses,
            vec![
                "0x0000000000000000000000000000000000000000000000000000000000000002"
                    .parse()
                    .unwrap(),
                "0x0000000000000000000000000000000000000000000000000000000000000003"
                    .parse()
                    .unwrap()
            ]
        );
    }
}
