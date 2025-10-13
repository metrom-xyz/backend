use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::{U256, ruint};
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        ByChainTypeAndId,
        address::Address,
        campaign_target::{AaveV3BridgeAndSupplyTarget, AaveV3Target, HoldFungibleAssetTarget},
        chain_type::ChainType,
    },
};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;

pub const MIN_AAVE_V3_BRIDGE_AND_SUPPLY_BOOSTING_FACTOR: U256 = U256_1_000_000;
pub const MAX_AAVE_V3_BRIDGE_AND_SUPPLY_BOOSTING_FACTOR: U256 = ruint::uint!(5_000_000_U256);

pub async fn validate_aave_v3_target(
    chain_type: ChainType,
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    brand: String,
    market: Address,
    collateral: Address,
) -> anyhow::Result<AaveV3Target> {
    if market.is_zero() {
        anyhow::bail!("Zero address market")
    }

    if collateral.is_zero() {
        anyhow::bail!("Zero address collateral")
    }

    let mut collaterals = HashSet::new();
    collaterals.insert(collateral);

    resolver_client
        .resolve_aave_v3_collaterals_in_chain_for_brand_and_market(
            chain_type,
            chain_id,
            brand.clone(),
            market,
            collaterals,
        )
        .await
        .with_context(|| {
            format!("Could not resolve collateral for address {collateral} in market {market}")
        })?;

    Ok(AaveV3Target {
        brand,
        market,
        collateral,
    })
}

pub async fn validate_aave_v3_bridge_and_supply_target(
    chain_type: ChainType,
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    bridge_brand: String,
    boosting_factor: U256,
    aave_v3_target: AaveV3Target,
) -> anyhow::Result<AaveV3BridgeAndSupplyTarget> {
    if boosting_factor < MIN_AAVE_V3_BRIDGE_AND_SUPPLY_BOOSTING_FACTOR
        || boosting_factor > MAX_AAVE_V3_BRIDGE_AND_SUPPLY_BOOSTING_FACTOR
    {
        anyhow::bail!("Invalid boosting factor {boosting_factor} provided");
    }

    let bridge_data_source = data_sources_registry
        .try_get_bridge(chain_type, chain_id, &bridge_brand)
        .with_context(|| {
            format!(
                "No registered bridge data source with brand {}",
                bridge_brand
            )
        })?;
    let supported_assets = bridge_data_source
        .fetch_supported_assets()
        .await
        .with_context(|| {
            format!(
                "Could not fetch supported assets from bridge with brand {}",
                bridge_brand
            )
        })?;

    let collateral = aave_v3_target.collateral;
    if !supported_assets.contains(&collateral) {
        anyhow::bail!(
            "The asset {collateral} is not among the supported ones for bridge with brand {bridge_brand}",
        );
    }

    Ok(AaveV3BridgeAndSupplyTarget {
        bridge_brand,
        aave_v3_brand: aave_v3_target.brand,
        aave_v3_market: aave_v3_target.market,
        aave_v3_collateral: aave_v3_target.collateral,
        boosting_factor,
    })
}

pub async fn validate_hold_fungible_asset_target(
    chain_type: ChainType,
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    asset: Address,
    staking_assets: Vec<Address>,
) -> anyhow::Result<HoldFungibleAssetTarget> {
    data_sources_registry
        .try_get_fungible_asset(chain_type, chain_id)
        .with_context(|| {
            format!(
                "No registered fungible asset data source for chain with type {chain_type} and id {chain_id}"
            )
        })?;

    let mut selector: ByChainTypeAndId<HashSet<Address>> = HashMap::new();
    let entry = selector
        .entry(chain_type)
        .or_default()
        .entry(chain_id)
        .or_default();
    entry.insert(asset);
    entry.extend(staking_assets.clone());
    let resolved_assets = resolver_client
        .resolve_priced_tokens_with_total_supply(selector)
        .await
        .context("Could not resolve assets")?
        .remove(&chain_type)
        .with_context(|| format!("Could not resolve assets for chain with type {chain_type}"))?
        .remove(&chain_id)
        .with_context(|| format!("Could not resolve assets for chain with id {chain_id}"))?;

    if !resolved_assets.contains_key(&asset) {
        anyhow::bail!("Could not resolve asset with address {asset}");
    }

    for address in &staking_assets {
        if !resolved_assets.contains_key(address) {
            anyhow::bail!("Could not resolve staking asset with address {address}");
        }
    }

    Ok(HoldFungibleAssetTarget {
        asset,
        staking_assets,
    })
}
