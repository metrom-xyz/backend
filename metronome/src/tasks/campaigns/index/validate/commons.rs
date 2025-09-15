use std::{collections::HashSet, sync::Arc};

use anyhow::Context;
use metrom_commons::types::{address::Address, chain_type::ChainType};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

use crate::db::indexing::{IndexedAaveV3BridgeAndSupplyTarget, IndexedAaveV3Target};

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
    aave_v3_data: IndexedAaveV3Target,
) -> anyhow::Result<IndexedAaveV3BridgeAndSupplyTarget> {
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
    })
}
