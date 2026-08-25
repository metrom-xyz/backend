use std::{collections::HashSet, sync::Arc};

use anyhow::Context;
use metrom_commons::types::{
    address::Address,
    amm::Amm,
    amm_pool_id::AmmPoolId,
    amm_pool_liquidity_type::AmmPoolLiquidityType,
    campaign_target::{AmmPoolLiquidityTarget, HoldFungibleAssetTarget, OdysseyTarget},
    chain_type::ChainType,
    specification::Specification,
};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::{ResolveError, ResolverClient};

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
            | Amm::Thala
            | Amm::UniswapV4
            | Amm::Orca
            | Amm::Cetus => true,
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

    if let Some(specification) = specification.as_ref()
        && specification.price_range.is_some()
    {
        let supports_price_range = match resolved_pool.amm {
            Amm::AlgebraIntegral
            | Amm::UniswapV3
            | Amm::PancakeV3
            | Amm::Izumi
            | Amm::Croc
            | Amm::Nuri
            | Amm::Hyperion
            | Amm::Thala
            | Amm::UniswapV4
            | Amm::Orca
            | Amm::Cetus => true,
            Amm::Velodrome
            | Amm::Carbon
            | Amm::Curve
            | Amm::BalancerV3
            | Amm::Lithos
            | Amm::Stabull => false,
        };

        if !supports_price_range {
            anyhow::bail!(
                "Targeted pool {} does not support price ranges, but a price range was in the specification",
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

    match resolver_client
        .resolve_fungible_asset(chain_type, chain_id, asset)
        .await
    {
        Ok(_) => Ok(HoldFungibleAssetTarget { asset }),
        Err(ResolveError::Missing) => anyhow::bail!(
            "Fungible asset {asset} is not supported on chain with type {chain_type} and id {chain_id}"
        ),
        Err(cause) => Err(anyhow::Error::new(cause).context(format!(
            "Could not resolve fungible asset {asset} on chain with type {chain_type} and id {chain_id}"
        ))),
    }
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
