use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::{U256, ruint};
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{ByChainTypeAndId, address::Address, chain_type::ChainType},
};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

use crate::db::indexing::{
    IndexedAaveV3BridgeAndSupplyTarget, IndexedAaveV3Target, IndexedHoldFungibleAssetTarget,
};

pub const MIN_AAVE_V3_BRIDGE_AND_SUPPLY_BOOSTING_FACTOR: U256 = U256_1_000_000;
pub const MAX_AAVE_V3_BRIDGE_AND_SUPPLY_BOOSTING_FACTOR: U256 = ruint::uint!(5_000_000_U256);

pub async fn validate_aave_v3_data(
    chain_type: ChainType,
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    brand: String,
    market: Address,
    collateral: Address,
) -> anyhow::Result<IndexedAaveV3Target> {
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
        .in_current_span()
        .await
        .with_context(|| {
            format!("Could not resolve collateral for address {collateral} in market {market}")
        })?;

    Ok(IndexedAaveV3Target {
        brand,
        market_address: market,
        collateral_address: collateral,
    })
}

pub async fn validate_aave_v3_bridge_and_supply_data(
    chain_type: ChainType,
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    bridge_brand: String,
    boosting_factor: U256,
    aave_v3_data: IndexedAaveV3Target,
) -> anyhow::Result<IndexedAaveV3BridgeAndSupplyTarget> {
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

    let collateral_address = aave_v3_data.collateral_address;
    if !supported_assets.contains(&collateral_address) {
        anyhow::bail!(
            "The asset {} is not among the supported ones for bridge with id {}",
            collateral_address,
            bridge_brand
        );
    }

    Ok(IndexedAaveV3BridgeAndSupplyTarget {
        bridge_brand,
        aave_v3_brand: aave_v3_data.brand,
        aave_v3_market_address: aave_v3_data.market_address,
        aave_v3_collateral_address: aave_v3_data.collateral_address,
        boosting_factor,
    })
}

pub async fn validate_hold_fungible_asset_data(
    chain_type: ChainType,
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    asset_address: Address,
    staking_asset_addresses: Vec<Address>,
) -> anyhow::Result<IndexedHoldFungibleAssetTarget> {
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
    entry.insert(asset_address);
    entry.extend(staking_asset_addresses.clone());
    let resolved_assets = resolver_client
        .resolve_unpriced_tokens(selector)
        .await
        .context("Could not resolve assets")?
        .remove(&chain_type)
        .with_context(|| format!("Could not resolve assets for chain with type {chain_type}"))?
        .remove(&chain_id)
        .with_context(|| format!("Could not resolve assets for chain with id {chain_id}"))?;

    if !resolved_assets.contains_key(&asset_address) {
        anyhow::bail!("Could not resolve asset with address {asset_address}");
    }

    for address in staking_asset_addresses.iter() {
        if !resolved_assets.contains_key(address) {
            anyhow::bail!("Could not resolve staking asset with address {address}");
        }
    }

    Ok(IndexedHoldFungibleAssetTarget {
        asset_address,
        staking_asset_addresses,
    })
}
