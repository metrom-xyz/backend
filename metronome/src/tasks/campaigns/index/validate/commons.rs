use std::{collections::HashSet, sync::Arc};

use alloy::primitives::{U256, ruint};
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        address::Address,
        amm::Amm,
        amm_pool_id::AmmPoolId,
        amm_pool_liquidity_type::AmmPoolLiquidityType,
        campaign_target::{
            AaveV3BridgeAndSupplyTarget, AmmPoolLiquidityTarget, HoldFungibleAssetTarget,
            OdysseyTarget,
        },
        chain_type::ChainType,
        specification::Specification,
    },
};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;

pub const MIN_AAVE_V3_BRIDGE_AND_SUPPLY_BOOSTING_FACTOR: U256 = U256_1_000_000;
pub const MAX_AAVE_V3_BRIDGE_AND_SUPPLY_BOOSTING_FACTOR: U256 = ruint::uint!(5_000_000_U256);

pub async fn validate_amm_pool_liquidity_data(
    chain_type: ChainType,
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    specification: Option<&Specification>,
    pool_id: AmmPoolId,
) -> anyhow::Result<AmmPoolLiquidityTarget> {
    let resolved_pool = resolver_client
        .resolve_amm_pool_without_tvl(chain_type, chain_id, pool_id)
        .await
        .with_context(|| format!("Could not resolve pool with id {pool_id}"))?;

    if let Some(specification) = specification.as_ref()
        && specification.weighting.is_some()
    {
        let supports_weighting = match resolved_pool.amm {
            Amm::AlgebraIntegral
            | Amm::UniswapV3
            | Amm::PancakeV3
            | Amm::Izumi
            | Amm::Croc
            | Amm::Hyperion
            | Amm::Thala => true,
            Amm::Velodrome | Amm::Nuri => {
                resolved_pool.liquidity_type == AmmPoolLiquidityType::Concentrated
            }
            Amm::Carbon | Amm::Curve | Amm::BalancerV3 | Amm::Lithos | Amm::Stabull => false,
        };

        if !supports_weighting {
            anyhow::bail!(
                "Targeted pool {} does not support weighting, but a weighting config was in the specification",
                resolved_pool.amm
            );
        }
    }

    Ok(AmmPoolLiquidityTarget {
        pool: pool_id,
        dex: resolved_pool.dex,
        amm: resolved_pool.amm,
        tick: None,
        sqrt_price_x96: None,
    })
}

pub async fn validate_aave_v3_data(
    chain_type: ChainType,
    chain_id: i32,
    resolver_client: Arc<ResolverClient>,
    brand: String,
    market: Address,
    collaterals: Vec<Address>,
) -> anyhow::Result<()> {
    if market.is_zero() {
        anyhow::bail!("Zero address market")
    }

    if collaterals.is_empty() || collaterals.iter().any(|collateral| collateral.is_zero()) {
        anyhow::bail!("Empty or zero address collaterals")
    }

    let resolved = resolver_client
        .resolve_aave_v3_collaterals_in_chain_for_brand_and_market(
            chain_type,
            chain_id,
            brand.clone(),
            market,
            collaterals.clone().into_iter().collect(),
        )
        .await
        .with_context(|| format!("Could not resolve collaterals in market {market}"))?;

    for collateral in collaterals {
        if !resolved.contains_key(&collateral) {
            anyhow::bail!("Could not resolve candidate Aave v3 collateral {collateral}")
        }
    }

    Ok(())
}

pub async fn validate_aave_v3_bridge_and_supply_data(
    chain_type: ChainType,
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    target: &AaveV3BridgeAndSupplyTarget,
) -> anyhow::Result<()> {
    let boosting_factor = target
        .boosting_factor
        .context("No boosting factory on target")?;

    if boosting_factor < MIN_AAVE_V3_BRIDGE_AND_SUPPLY_BOOSTING_FACTOR
        || boosting_factor > MAX_AAVE_V3_BRIDGE_AND_SUPPLY_BOOSTING_FACTOR
    {
        anyhow::bail!("Invalid boosting factor {boosting_factor} provided");
    }

    let bridge_data_source = data_sources_registry
        .try_get_bridge(chain_type, chain_id, &target.bridge_brand)
        .with_context(|| {
            format!(
                "No registered bridge data source with brand {}",
                target.bridge_brand
            )
        })?;
    let supported_assets = bridge_data_source
        .fetch_supported_assets()
        .await
        .with_context(|| {
            format!(
                "Could not fetch supported assets from bridge with brand {}",
                target.bridge_brand
            )
        })?;

    let collateral = target.aave_v3_collateral;
    if !supported_assets.contains(&collateral) {
        anyhow::bail!(
            "The asset {} is not among the supported ones for bridge with brand {}",
            collateral,
            target.bridge_brand
        );
    }

    Ok(())
}

pub async fn validate_hold_fungible_asset_target(
    chain_type: ChainType,
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    asset: Address,
) -> anyhow::Result<HoldFungibleAssetTarget> {
    data_sources_registry
        .try_get_fungible_asset(chain_type, chain_id)
        .with_context(|| {
            format!(
                "No registered fungible asset data source for chain with type {chain_type} and id {chain_id}"
            )
        })?;

    resolver_client
        .resolve_priced_token_with_total_supply(chain_type, chain_id, asset)
        .await
        .with_context(|| {
            format!(
                "Could not resolve asset {asset} in chain with type {chain_type} and id {chain_id}"
            )
        })?;

    Ok(HoldFungibleAssetTarget { asset })
}

pub async fn validate_odyssey_target(
    chain_type: ChainType,
    chain_id: i32,
    data_sources_registry: Arc<DataSourcesRegistry>,
    resolver_client: Arc<ResolverClient>,
    brand: String,
    strategy_id: i32,
    asset: Address,
) -> anyhow::Result<OdysseyTarget> {
    data_sources_registry
        .try_get_odyssey(chain_type, chain_id, &brand)
        .with_context(|| {
            format!(
                "No registered Odyssey data source for chain with type {chain_type} and id {chain_id} and brand {brand}"
            )
        })?;

    let mut assets = HashSet::new();
    assets.insert(asset);
    let resolved = resolver_client
        .resolve_odyssey_strategy_assets_in_chain_for_brand_and_strategy_id(
            chain_type,
            chain_id,
            brand.clone(),
            strategy_id,
            assets,
        )
        .await
        .with_context(|| {
            format!(
                "Could not resolve asset {asset} in chain with type {chain_type} and id {chain_id}"
            )
        })?;

    if !resolved.contains_key(&asset) {
        anyhow::bail!(
            "Could not resolve asset {asset} for Odyssey instance with brand {brand} in chain with type {chain_type} and id {chain_id}"
        )
    }

    Ok(OdysseyTarget {
        brand,
        strategy_id,
        asset,
    })
}
