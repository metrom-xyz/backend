use anyhow::Context;
use chrono::{DateTime, NaiveDateTime, Utc};
use futures::try_join;
use metrom_commons::{
    nested_entry_or_default, remove_nested,
    types::{
        ByChainTypeAndId, address::Address, amm_pool_id::AmmPoolId,
        campaign_target::CampaignTarget, chain_type::ChainType, serde::SerdeNativeI32,
        specification::KpiGoal,
    },
};
use metrom_resolver_client::{AaveV3UsdNetSupplySelector, ResolverClient};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;
use crate::db::{
    aave_v3_measurements::{
        InsertableAaveV3CollateralMeasurement, InsertableAaveV3UsdNetSupplyMeasurement,
        InsertableOdysseyStrategyAssetMeasurement,
    },
    liquity_v2_measurements::InsertableLiquityV2CollateralMeasurement,
};

pub struct MeasureParams {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub db: Arc<Db>,
    pub resolver: Arc<ResolverClient>,
}

pub async fn measure(time: DateTime<Utc>, params: Arc<MeasureParams>) -> anyhow::Result<()> {
    let time = time.naive_utc();

    let measurable_bundles = params
        .db
        .get_measurable_bundles(params.chain_type, params.chain_id, time)
        .await
        .context("Could not get measurable campaigns from the database")?;

    #[derive(Default)]
    struct Selectors {
        amm_pool_tvls: HashSet<AmmPoolId>,
        liquity_v2_collaterals: HashMap<String, HashSet<Address>>,
        aave_v3_collaterals: HashMap<String, HashMap<Address, HashSet<Address>>>,
        aave_v3_usd_net_supplies:
            HashMap<String, HashMap<Address, HashSet<AaveV3UsdNetSupplySelector>>>,
        odyssey_strategy_assets: HashMap<String, HashMap<SerdeNativeI32, HashSet<Address>>>,
    }

    let mut selectors = Selectors::default();

    for bundle in measurable_bundles {
        match bundle.kpi_distribution.goal {
            KpiGoal::RangePoolTvl { .. } => match bundle.target {
                CampaignTarget::AmmPoolLiquidity(target) => {
                    selectors.amm_pool_tvls.insert(target.pool);
                }
                CampaignTarget::LiquityV2Debt(target) => {
                    nested_entry_or_default!(selectors.liquity_v2_collaterals, target.0.brand)
                        .insert(target.0.collateral);
                }
                CampaignTarget::LiquityV2StabilityPool(target) => {
                    nested_entry_or_default!(selectors.liquity_v2_collaterals, target.0.brand)
                        .insert(target.0.collateral);
                }
                CampaignTarget::AaveV3Supply(target) => {
                    nested_entry_or_default!(
                        selectors.aave_v3_collaterals,
                        target.0.brand,
                        target.0.market
                    )
                    .insert(target.0.collateral);
                }
                CampaignTarget::AaveV3Borrow(target) => {
                    nested_entry_or_default!(
                        selectors.aave_v3_collaterals,
                        target.0.brand,
                        target.0.market
                    )
                    .insert(target.0.collateral);
                }
                CampaignTarget::AaveV3NetSupply(target) => {
                    nested_entry_or_default!(
                        selectors.aave_v3_usd_net_supplies,
                        target.brand,
                        target.market
                    )
                    .insert(AaveV3UsdNetSupplySelector {
                        address: target.collateral,
                        blacklisted_cross_borrow_collaterals: target
                            .blacklisted_cross_borrow_collaterals
                            .clone(),
                    });
                }
                CampaignTarget::Odyssey(target) => {
                    let strategy_id = SerdeNativeI32(target.strategy_id);
                    nested_entry_or_default!(
                        selectors.odyssey_strategy_assets,
                        target.brand,
                        strategy_id
                    )
                    .insert(target.asset);
                }
                CampaignTarget::Empty(_)
                | CampaignTarget::GmxV1Liquidity(_)
                | CampaignTarget::HoldFungibleAsset(_)
                | CampaignTarget::Erc4626Vault(_) => {}
            },
        };
    }

    try_join!(
        process_tvl_measurements(
            params.resolver.clone(),
            params.db.clone(),
            params.chain_type,
            params.chain_id,
            selectors.amm_pool_tvls,
            time
        ),
        process_liquity_v2_measurements(
            params.resolver.clone(),
            params.db.clone(),
            params.chain_type,
            params.chain_id,
            selectors.liquity_v2_collaterals,
            time
        ),
        process_aave_v3_collateral_measurements(
            params.resolver.clone(),
            params.db.clone(),
            params.chain_type,
            params.chain_id,
            selectors.aave_v3_collaterals,
            time
        ),
        process_aave_v3_usd_net_supply_measurements(
            params.resolver.clone(),
            params.db.clone(),
            params.chain_type,
            params.chain_id,
            selectors.aave_v3_usd_net_supplies,
            time
        ),
        process_odyssey_measurements(
            params.resolver.clone(),
            params.db.clone(),
            params.chain_type,
            params.chain_id,
            selectors.odyssey_strategy_assets,
            time,
        ),
    )
    .context("Could not perform measurements")?;

    Ok(())
}

async fn process_tvl_measurements(
    resolver: Arc<ResolverClient>,
    db: Arc<Db>,
    chain_type: ChainType,
    chain_id: i32,
    amm_pool_ids: HashSet<AmmPoolId>,
    time: NaiveDateTime,
) -> anyhow::Result<()> {
    if amm_pool_ids.is_empty() {
        return Ok(());
    }

    let mut selector: ByChainTypeAndId<HashSet<AmmPoolId>> = HashMap::new();
    nested_entry_or_default!(selector, chain_type).insert(chain_id, amm_pool_ids.clone());

    let mut tvls = resolver
        .resolve_amm_pool_tvls(selector)
        .await
        .context("Could not fetch AMM pool TVLs")?
        .remove(&chain_type)
        .with_context(|| {
            format!("Could not resolved AMM pool TVLs in chain with type {chain_type}",)
        })?
        .remove(&chain_id)
        .with_context(|| {
            format!(
                "Could not resolved AMM pool TVLs in chain with type {chain_type} and id {chain_id}"
            )
        })?;

    let mut measurements = vec![];
    for id in amm_pool_ids.into_iter() {
        if let Some(measurement) = tvls.remove(&id) {
            measurements.push((id, measurement));
        } else {
            tracing::warn!(
                "Could not measure TVL of pool with id {} in chain with id {}",
                id,
                chain_id
            );
        }
    }

    db.insert_amm_pool_tvl_measurements(chain_type, chain_id, time, measurements)
        .await
}

async fn process_liquity_v2_measurements(
    resolver: Arc<ResolverClient>,
    db: Arc<Db>,
    chain_type: ChainType,
    chain_id: i32,
    liquity_v2_collaterals: HashMap<String, HashSet<Address>>,
    time: NaiveDateTime,
) -> anyhow::Result<()> {
    if liquity_v2_collaterals.is_empty() {
        return Ok(());
    }

    let mut selector: ByChainTypeAndId<HashMap<String, HashSet<Address>>> = HashMap::new();
    nested_entry_or_default!(selector, chain_type).insert(chain_id, liquity_v2_collaterals.clone());

    let mut resolved_collaterals = resolver
        .resolve_liquity_v2_collaterals(selector)
        .await
        .context("Could not fetch Liquity v2 collaterals")?
        .remove(&chain_type)
        .with_context(|| {
            format!(
                "Could not resolved Liquity v2 collaterals in chain with type {chain_type}",
            )
        })?
        .remove(&chain_id)
        .with_context(|| {
            format!(
                "Could not resolved Liquity v2 collaterals in chain with type {chain_type} and id {chain_id}"
            )
        })?;

    let mut measurements = vec![];

    for (brand, collaterals) in liquity_v2_collaterals {
        if let Some(mut resolved_collaterals_by_brand) = resolved_collaterals.remove(&brand) {
            for collateral in collaterals.into_iter() {
                if let Some(resolved_collateral) = resolved_collaterals_by_brand.remove(&collateral)
                {
                    measurements.push(InsertableLiquityV2CollateralMeasurement {
                        brand: brand.clone(),
                        address: collateral,
                        minted_debt: resolved_collateral.minted_debt,
                        stablity_pool_debt: resolved_collateral.stability_pool_debt,
                    });
                } else {
                    tracing::warn!(
                        "Could not measure Liquity v2 collaterals in chain with type {} and id {}",
                        chain_type,
                        chain_id
                    );
                }
            }
        } else {
            tracing::warn!(
                "Could not measure Liquity v2 collaterals in chain with type {} and id {}",
                chain_type,
                chain_id
            );
        }
    }

    db.insert_liquity_v2_collateral_measurements(chain_type, chain_id, time, measurements)
        .await
}

async fn process_aave_v3_collateral_measurements(
    resolver: Arc<ResolverClient>,
    db: Arc<Db>,
    chain_type: ChainType,
    chain_id: i32,
    aave_v3_collaterals: HashMap<String, HashMap<Address, HashSet<Address>>>,
    time: NaiveDateTime,
) -> anyhow::Result<()> {
    if aave_v3_collaterals.is_empty() {
        return Ok(());
    }

    let mut selector: ByChainTypeAndId<HashMap<String, HashMap<Address, HashSet<Address>>>> =
        HashMap::new();

    nested_entry_or_default!(selector, chain_type).insert(chain_id, aave_v3_collaterals.clone());

    let mut resolved_collaterals = resolver
        .resolve_aave_v3_collaterals(selector)
        .await
        .context("Could not resolve collaterals")?;

    let mut resolved_collaterals = remove_nested!(
        resolved_collaterals,
        chain_type,
        chain_id
    ).with_context(|| {
        format!(
            "Could not find resolved Aave v3 collaterals in chain with type {chain_type} and id {chain_id}"
        )
    })?;

    let mut measurements = vec![];

    for (brand, markets) in aave_v3_collaterals {
        let mut resolved_by_brand = match resolved_collaterals.remove(&brand) {
            Some(item) => item,
            None => {
                tracing::warn!(
                    "Could not measure Aave v3 collaterals in chain with type {chain_type} and id {chain_id} for brand {brand}"
                );
                continue;
            }
        };

        for (market, collaterals) in markets {
            let mut resolved_by_market = match resolved_by_brand.remove(&market) {
                Some(item) => item,
                None => {
                    tracing::warn!(
                        "Could not measure Aave v3 collaterals in chain with type {chain_type} and id {chain_id} for brand {brand} and market {market}"
                    );
                    continue;
                }
            };

            for collateral in collaterals {
                if let Some(resolved_collateral) = resolved_by_market.remove(&collateral) {
                    measurements.push(InsertableAaveV3CollateralMeasurement {
                        brand: brand.clone(),
                        market,
                        collateral,
                        usd_supply: resolved_collateral.usd_supply,
                        usd_debt: resolved_collateral.usd_debt,
                    });
                    continue;
                } else {
                    tracing::warn!(
                        "Could not measure Aave v3 collaterals in chain with type {chain_type} and id {chain_id} for brand {brand} and market {market} and collateral {collateral}"
                    );
                    continue;
                }
            }
        }
    }

    db.insert_aave_v3_collateral_measurements(chain_type, chain_id, time, measurements)
        .await
}

async fn process_aave_v3_usd_net_supply_measurements(
    resolver: Arc<ResolverClient>,
    db: Arc<Db>,
    chain_type: ChainType,
    chain_id: i32,
    aave_v3_usd_net_supplies: HashMap<
        String,
        HashMap<Address, HashSet<AaveV3UsdNetSupplySelector>>,
    >,
    time: NaiveDateTime,
) -> anyhow::Result<()> {
    if aave_v3_usd_net_supplies.is_empty() {
        return Ok(());
    }

    let mut selector: ByChainTypeAndId<
        HashMap<String, HashMap<Address, HashSet<AaveV3UsdNetSupplySelector>>>,
    > = HashMap::new();
    nested_entry_or_default!(selector, chain_type)
        .insert(chain_id, aave_v3_usd_net_supplies.clone());
    let mut resolved_usd_net_supplies = resolver
        .resolve_all_aave_v3_usd_net_supplies(selector)
        .await
        .context("Could not resolve USD net supply")?;

    let mut resolved_usd_net_supplies = remove_nested!(
        resolved_usd_net_supplies,
        chain_type,
        chain_id
    ).with_context(|| format!(
        "Could not find resolved Aave v3 USD net supplies in chain with type {chain_type} and id {chain_id}"
    ))?;

    let mut measurements = vec![];

    for (brand, markets) in aave_v3_usd_net_supplies {
        let mut resolved_by_brand = match resolved_usd_net_supplies.remove(&brand) {
            Some(item) => item,
            None => {
                tracing::warn!(
                    "Could not measure Aave v3 USD net supply in chain with type {chain_type} and id {chain_id} for brand {brand}"
                );
                continue;
            }
        };

        for (market, selectors) in markets {
            let mut resolved_by_market = match resolved_by_brand.remove(&market) {
                Some(item) => item,
                None => {
                    tracing::warn!(
                        "Could not measure Aave v3 USD net supply in chain with type {chain_type} and id {chain_id} for brand {brand} and market {market}"
                    );
                    continue;
                }
            };

            for selector in selectors {
                let collateral = selector.address;
                if let Some(resolved_usd_net_supply) = resolved_by_market.remove(&selector) {
                    measurements.push(InsertableAaveV3UsdNetSupplyMeasurement {
                        brand: brand.clone(),
                        market,
                        collateral,
                        blacklisted_cross_borrow_collaterals: selector
                            .blacklisted_cross_borrow_collaterals,
                        usd_net_supply: resolved_usd_net_supply,
                    });
                    continue;
                } else {
                    tracing::warn!(
                        "Could not measure Aave v3 USD net supply in chain with type {chain_type} and id {chain_id} for brand {brand} and market {market} and collateral {collateral}"
                    );
                    continue;
                }
            }
        }
    }

    db.insert_aave_v3_usd_net_supply_measurements(chain_type, chain_id, time, measurements)
        .await
}

async fn process_odyssey_measurements(
    resolver: Arc<ResolverClient>,
    db: Arc<Db>,
    chain_type: ChainType,
    chain_id: i32,
    odysey_strategy_assets: HashMap<String, HashMap<SerdeNativeI32, HashSet<Address>>>,
    time: NaiveDateTime,
) -> anyhow::Result<()> {
    if odysey_strategy_assets.is_empty() {
        return Ok(());
    }

    let mut selector: ByChainTypeAndId<HashMap<String, HashMap<SerdeNativeI32, HashSet<Address>>>> =
        HashMap::new();
    nested_entry_or_default!(selector, chain_type).insert(chain_id, odysey_strategy_assets.clone());
    let mut resolved_odyssey_strategy_assets = resolver
        .resolve_all_odyssey_strategy_assets(selector)
        .await
        .context("Could not resolve Odyssey strategy assets")?;

    let mut resolved_odyssey_strategy_assets = remove_nested!(
        resolved_odyssey_strategy_assets,
        chain_type,
        chain_id
    ).with_context(|| format!(
        "Could not find resolved Odyssey strategy assets in chain with type {chain_type} and id {chain_id}"
    ))?;

    let mut measurements = vec![];

    for (brand, strategy_assets) in odysey_strategy_assets {
        let mut resolved_by_brand = match resolved_odyssey_strategy_assets.remove(&brand) {
            Some(item) => item,
            None => {
                tracing::warn!(
                    "Could not measure Odyssey strategy assets in chain with type {chain_type} and id {chain_id} for brand {brand}"
                );
                continue;
            }
        };

        for (strategy_id, assets) in strategy_assets {
            let mut resolved_by_strategy_id = match resolved_by_brand.remove(&strategy_id) {
                Some(item) => item,
                None => {
                    tracing::warn!(
                        "Could not measure Odyssey strategy assets in chain with type {chain_type} and id {chain_id} for brand {brand} and strategy id {strategy_id}"
                    );
                    continue;
                }
            };

            for asset in assets {
                if let Some(resolved_odyssey_strategy_asset) =
                    resolved_by_strategy_id.remove(&asset)
                {
                    measurements.push(InsertableOdysseyStrategyAssetMeasurement {
                        brand: brand.clone(),
                        strategy_id: strategy_id.0,
                        asset,
                        usd_total_deposited: resolved_odyssey_strategy_asset.usd_total_deposited,
                        usd_total_allocated: resolved_odyssey_strategy_asset.usd_total_allocated,
                    });
                    continue;
                } else {
                    tracing::warn!(
                        "Could not measure Odyssey strategy assets in chain with type {chain_type} and id {chain_id} for brand {brand} and strategy id {strategy_id} and asset {asset}"
                    );
                    continue;
                }
            }
        }
    }

    db.insert_odyssey_strategy_asset_measurements(chain_type, chain_id, time, measurements)
        .await
}
