use anyhow::Context;
use chrono::{DateTime, NaiveDateTime, Utc};
use metrom_commons::types::{
    ByChainTypeAndId, address::Address, amm_pool_id::AmmPoolId, campaign_target::CampaignTarget,
    chain_type::ChainType, specification::KpiGoal,
};
use metrom_resolver_client::ResolverClient;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use tokio::try_join;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;
use crate::db::{
    aave_v3_measurements::InsertableAaveV3CollateralMeasurement,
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

    let mut pool_ids = HashSet::new();
    let mut liquity_v2_brands_and_collaterals: HashMap<String, HashSet<Address>> = HashMap::new();
    let mut aave_v3_brands_markets_and_collaterals: HashMap<
        String,
        HashMap<Address, HashSet<Address>>,
    > = HashMap::new();

    for bundle in measurable_bundles {
        match bundle.kpi_specification.goal {
            KpiGoal::RangePoolTvl { .. } => match bundle.target {
                CampaignTarget::AmmPoolLiquidity(target)
                | CampaignTarget::JumperWhitelistedAmmPoolLiquidity(target) => {
                    pool_ids.insert(target.pool);
                }
                CampaignTarget::LiquityV2Debt(target)
                | CampaignTarget::LiquityV2StabilityPool(target) => {
                    liquity_v2_brands_and_collaterals
                        .entry(target.brand)
                        .or_default()
                        .insert(target.collateral);
                }
                CampaignTarget::AaveV3Supply(target)
                | CampaignTarget::AaveV3Borrow(target)
                | CampaignTarget::AaveV3NetSupply(target) => {
                    aave_v3_brands_markets_and_collaterals
                        .entry(target.brand)
                        .or_default()
                        .entry(target.market)
                        .or_default()
                        .insert(target.collateral);
                }
                CampaignTarget::Empty(_)
                | CampaignTarget::GmxV1Liquidity(_)
                | CampaignTarget::AaveV3BridgeAndSupply(_)
                | CampaignTarget::HoldFungibleAsset(_) => {}
            },
        };
    }

    try_join!(
        process_tvl_measurements(
            params.resolver.clone(),
            params.db.clone(),
            params.chain_type,
            params.chain_id,
            pool_ids,
            time
        ),
        process_liquity_v2_measurements(
            params.resolver.clone(),
            params.db.clone(),
            params.chain_type,
            params.chain_id,
            liquity_v2_brands_and_collaterals,
            time
        ),
        process_aave_v3_measurements(
            params.resolver.clone(),
            params.db.clone(),
            params.chain_type,
            params.chain_id,
            aave_v3_brands_markets_and_collaterals,
            time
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
    selector
        .entry(chain_type)
        .or_default()
        .insert(chain_id, amm_pool_ids.clone());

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
    liquity_v2_brands_and_collaterals: HashMap<String, HashSet<Address>>,
    time: NaiveDateTime,
) -> anyhow::Result<()> {
    if liquity_v2_brands_and_collaterals.is_empty() {
        return Ok(());
    }

    let mut selector: ByChainTypeAndId<HashMap<String, HashSet<Address>>> = HashMap::new();
    selector
        .entry(chain_type)
        .or_default()
        .insert(chain_id, liquity_v2_brands_and_collaterals.clone());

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

    for (brand, collaterals) in liquity_v2_brands_and_collaterals.into_iter() {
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

async fn process_aave_v3_measurements(
    resolver: Arc<ResolverClient>,
    db: Arc<Db>,
    chain_type: ChainType,
    chain_id: i32,
    aave_v3_brands_markets_and_collaterals: HashMap<String, HashMap<Address, HashSet<Address>>>,
    time: NaiveDateTime,
) -> anyhow::Result<()> {
    if aave_v3_brands_markets_and_collaterals.is_empty() {
        return Ok(());
    }

    let mut selector: ByChainTypeAndId<HashMap<String, HashMap<Address, HashSet<Address>>>> =
        HashMap::new();
    selector
        .entry(chain_type)
        .or_default()
        .insert(chain_id, aave_v3_brands_markets_and_collaterals.clone());

    let mut resolved_collaterals = resolver
        .resolve_aave_v3_collaterals(selector)
        .await
        .context("Could not fetch Aave v3 collaterals")?
        .remove(&chain_type)
        .with_context(|| {
            format!(
                "Could not resolved Aave v3 collaterals in chain with type {chain_type}",
            )
        })?
        .remove(&chain_id)
        .with_context(|| {
            format!(
                "Could not resolved Aave v3 collaterals in chain with type {chain_type} and id {chain_id}"
            )
        })?;

    let mut measurements = vec![];

    for (brand, markets) in aave_v3_brands_markets_and_collaterals.into_iter() {
        let mut resolved_by_brand = match resolved_collaterals.remove(&brand) {
            Some(item) => item,
            None => {
                tracing::warn!(
                    "Could not measure Aave v3 collaterals in chain with type {chain_type} and id {chain_id} for brand {brand}"
                );
                continue;
            }
        };

        for (market, collaterals) in markets.into_iter() {
            let mut resolved_by_market = match resolved_by_brand.remove(&market) {
                Some(item) => item,
                None => {
                    tracing::warn!(
                        "Could not measure Aave v3 collaterals in chain with type {chain_type} and id {chain_id} for brand {brand} and market {market}"
                    );
                    continue;
                }
            };

            for collateral in collaterals.into_iter() {
                if let Some(resolved_collateral) = resolved_by_market.remove(&collateral) {
                    measurements.push(InsertableAaveV3CollateralMeasurement {
                        brand: brand.clone(),
                        market,
                        collateral,
                        supply: resolved_collateral.usd_supply,
                        net_supply: resolved_collateral.usd_net_supply,
                        debt: resolved_collateral.usd_debt,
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
