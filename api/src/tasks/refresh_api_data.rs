use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::{U256, utils::format_units};
use anyhow::Context;
use futures::{TryFutureExt, try_join};
use metrom_commons::{
    constants::U256_1_000_000,
    get_nested, nested_entry_or_default,
    types::{
        ByChainTypeAndId, address::Address, amm_pool_id::AmmPoolId,
        campaign_target::CampaignTarget, serde::SerdeNativeI32, specification::KpiGoal,
    },
};
use metrom_data_sources::humanize_u256;
use metrom_resolver_client::{AaveV3UsdNetSupplySelector, ResolverClient, TickRange};

use crate::{
    constants::{F64_100, F64_SECONDS_IN_DAY, F64_SECONDS_IN_YEAR, MAX_APR},
    db::{
        Db,
        api_data::{ApiDataBundle, MeasurableDistributables},
    },
};

pub struct RefreshApiDataParams {
    pub db: Arc<Db>,
    pub resolver: Arc<ResolverClient>,
}

pub async fn refresh_api_data(params: Arc<RefreshApiDataParams>) -> anyhow::Result<()> {
    tracing::info!("Refreshing API datas");

    let campaigns = params
        .db
        .get_api_measurable_campaigns()
        .await
        .context("Could not fetch API measurable campaigns")?;

    #[derive(Default)]
    struct ResolverSelectors {
        priced_tokens: ByChainTypeAndId<HashSet<Address>>,
        priced_tokens_with_total_supplies: ByChainTypeAndId<HashSet<Address>>,
        amm_pools_with_tvl: ByChainTypeAndId<HashSet<AmmPoolId>>,
        liquity_v2_collaterals: ByChainTypeAndId<HashSet<String>>,
        gmx_v1_collaterals: ByChainTypeAndId<HashSet<String>>,
        amm_pool_liquidities_by_addresses: ByChainTypeAndId<HashMap<AmmPoolId, HashSet<Address>>>,
        amm_pool_liquidities_in_ranges: ByChainTypeAndId<HashMap<AmmPoolId, HashSet<TickRange>>>,
        aave_v3_collaterals: ByChainTypeAndId<HashMap<String, HashMap<Address, HashSet<Address>>>>,
        aave_v3_usd_net_supplies: ByChainTypeAndId<
            HashMap<String, HashMap<Address, HashSet<AaveV3UsdNetSupplySelector>>>,
        >,
        odyssey_strategy_assets:
            ByChainTypeAndId<HashMap<String, HashMap<SerdeNativeI32, HashSet<Address>>>>,
    }

    let mut selectors = ResolverSelectors::default();
    for campaign in &campaigns {
        let chain_type = campaign.chain_type;
        let chain_id = campaign.chain_id;

        match campaign.distributables {
            MeasurableDistributables::Rewards(ref rewards) => {
                for reward in rewards {
                    nested_entry_or_default!(selectors.priced_tokens, chain_type, chain_id)
                        .insert(reward.asset);
                }
            }
            MeasurableDistributables::FixedPoints(_) => {}
        }

        match campaign.target {
            CampaignTarget::AmmPoolLiquidity(ref target)
            | CampaignTarget::JumperWhitelistedAmmPoolLiquidity(ref target) => {
                nested_entry_or_default!(selectors.amm_pools_with_tvl, chain_type, chain_id)
                    .insert(target.pool);

                if let Some(price_range) = campaign
                    .specification
                    .as_ref()
                    .and_then(|specification| specification.price_range.as_ref())
                {
                    nested_entry_or_default!(
                        selectors.amm_pool_liquidities_in_ranges,
                        chain_type,
                        chain_id,
                        target.pool
                    )
                    .insert(TickRange {
                        from: price_range.from,
                        to: price_range.to,
                    });
                }

                if let Some(ref specification) = campaign.specification {
                    let selector = nested_entry_or_default!(
                        selectors.amm_pool_liquidities_by_addresses,
                        chain_type,
                        chain_id,
                        target.pool
                    );

                    if let Some(ref whitelist) = specification.whitelist {
                        selector.extend(whitelist.iter().cloned());
                    }
                    if let Some(ref blacklist) = specification.blacklist {
                        selector.extend(blacklist.iter().cloned());
                    }
                }
            }
            CampaignTarget::LiquityV2Debt(ref target)
            | CampaignTarget::LiquityV2StabilityPool(ref target) => {
                nested_entry_or_default!(selectors.liquity_v2_collaterals, chain_type, chain_id)
                    .insert(target.brand.clone());
            }
            CampaignTarget::GmxV1Liquidity(ref target) => {
                nested_entry_or_default!(selectors.gmx_v1_collaterals, chain_type, chain_id)
                    .insert(target.brand.clone());
            }
            CampaignTarget::Empty(_) => {
                // do nothing
            }
            CampaignTarget::AaveV3Supply(ref target) | CampaignTarget::AaveV3Borrow(ref target) => {
                nested_entry_or_default!(
                    selectors.aave_v3_collaterals,
                    chain_type,
                    chain_id,
                    target.brand.clone(),
                    target.market
                )
                .insert(target.collateral);
            }
            CampaignTarget::AaveV3NetSupply(ref target) => {
                nested_entry_or_default!(
                    selectors.aave_v3_collaterals,
                    chain_type,
                    chain_id,
                    target.brand.clone(),
                    target.market
                )
                .insert(target.collateral);
                nested_entry_or_default!(
                    selectors.aave_v3_usd_net_supplies,
                    chain_type,
                    chain_id,
                    target.brand.clone(),
                    target.market
                )
                .insert(AaveV3UsdNetSupplySelector {
                    address: target.collateral,
                    blacklisted_cross_borrow_collaterals: target
                        .blacklisted_cross_borrow_collaterals
                        .clone(),
                });
            }
            CampaignTarget::AaveV3BridgeAndSupply(ref target) => {
                nested_entry_or_default!(
                    selectors.aave_v3_collaterals,
                    chain_type,
                    chain_id,
                    target.aave_v3_brand.clone(),
                    target.aave_v3_market
                )
                .insert(target.aave_v3_collateral);
            }
            CampaignTarget::HoldFungibleAsset(ref target) => {
                nested_entry_or_default!(
                    selectors.priced_tokens_with_total_supplies,
                    chain_type,
                    chain_id
                )
                .insert(target.asset);
            }
            CampaignTarget::Odyssey(ref target) => {
                nested_entry_or_default!(
                    selectors.odyssey_strategy_assets,
                    chain_type,
                    chain_id,
                    target.brand.clone(),
                    SerdeNativeI32(target.strategy_id)
                )
                .insert(target.asset);
            }
        }
    }

    let (
        priced_tokens,
        priced_token_with_total_supplies,
        amm_pools_with_tvl_and_liquidity,
        liquidities_in_range,
        liquity_v2_collaterals,
        gmx_v1_collaterals,
        liquidities_by_addresses,
        aave_v3_collaterals,
        aave_v3_net_supplies,
        odyssey_strategy_assets,
    ) = try_join!(
        params
            .resolver
            .resolve_priced_tokens(selectors.priced_tokens)
            .map_err(|err| anyhow::anyhow!("Could not resolve priced tokens: {err:?}")),
        params
            .resolver
            .resolve_priced_tokens_with_total_supply(selectors.priced_tokens_with_total_supplies)
            .map_err(|err| anyhow::anyhow!(
                "Could not resolve priced token with total supplies: {err:?}"
            )),
        params
            .resolver
            .resolve_amm_pools_with_tvl_and_liquidity(selectors.amm_pools_with_tvl)
            .map_err(|err| anyhow::anyhow!("Could not resolve AMM pools with TVL: {err:?}")),
        params
            .resolver
            .resolve_amm_pool_active_ticks_and_liquidities_in_ranges(
                selectors.amm_pool_liquidities_in_ranges
            )
            .map_err(|err| anyhow::anyhow!(
                "Could not resolve AMM pools liquidities in ranges: {err:?}"
            )),
        params
            .resolver
            .resolve_all_liquity_v2_collaterals(selectors.liquity_v2_collaterals)
            .map_err(|err| anyhow::anyhow!("Could not resolve Liquity v2 collaterals: {err:?}")),
        params
            .resolver
            .resolve_all_gmx_v1_collaterals(selectors.gmx_v1_collaterals)
            .map_err(|err| anyhow::anyhow!("Could not resolve GMX v1 collaterals: {err:?}")),
        params
            .resolver
            .resolve_amm_pool_liquidities_by_addresses(selectors.amm_pool_liquidities_by_addresses)
            .map_err(|err| anyhow::anyhow!("Could not resolve liquidities by addresses: {err:?}")),
        params
            .resolver
            .resolve_all_aave_v3_collaterals(selectors.aave_v3_collaterals)
            .map_err(|err| anyhow::anyhow!("Could not resolve Aave v3 collaterals: {err:?}")),
        params
            .resolver
            .resolve_all_aave_v3_usd_net_supplies(selectors.aave_v3_usd_net_supplies)
            .map_err(|err| anyhow::anyhow!("Could not resolve Aave v3 USD net supplies: {err:?}")),
        params
            .resolver
            .resolve_all_odyssey_strategy_assets(selectors.odyssey_strategy_assets)
            .map_err(|err| anyhow::anyhow!("Could not resolve Odyssey strategy assets: {err:?}")),
    )?;

    let mut bundles = vec![];
    for campaign in campaigns {
        let id = campaign.id;
        let chain_type = campaign.chain_type;
        let chain_id = campaign.chain_id;

        let (total_usd_tvl, apr_adjusted_usd_tvl) = match campaign.target {
            CampaignTarget::AmmPoolLiquidity(ref target)
            | CampaignTarget::JumperWhitelistedAmmPoolLiquidity(ref target) => {
                let pool_id = target.pool;
                let resolved_amm_pool = get_nested!(
                    amm_pools_with_tvl_and_liquidity,
                    chain_type,
                    chain_id,
                    pool_id
                ).with_context(|| format!(
                    "Missing resolved pool in chain with type {chain_type} and id {chain_id} with pool id {pool_id}",
                ))?;

                let adjusted_liquidity = if let Some(ref specification) = campaign.specification {
                    if let Some(ref price_range) = specification.price_range {
                        if let Some(range_liquidity) = get_nested!(
                            liquidities_in_range,
                            chain_type,
                            chain_id,
                            pool_id,
                            TickRange {
                                from: price_range.from,
                                to: price_range.to
                            }
                        ) {
                            range_liquidity.liquidity_in_range.liquidity
                        } else {
                            resolved_amm_pool.liquidity
                        }
                    } else if let Some(ref whitelist) = specification.whitelist {
                        let mut valid_liquidity = U256::ZERO;
                        for address in whitelist {
                            if let Some(liquidity) = get_nested!(
                                liquidities_by_addresses,
                                chain_type,
                                chain_id,
                                pool_id,
                                address
                            ) {
                                valid_liquidity += liquidity;
                            }
                        }
                        valid_liquidity
                    } else if let Some(ref blacklist) = specification.blacklist {
                        let mut valid_liquidity = resolved_amm_pool.liquidity;
                        for address in blacklist {
                            if let Some(liquidity) = get_nested!(
                                liquidities_by_addresses,
                                chain_type,
                                chain_id,
                                pool_id,
                                address
                            ) {
                                if let Some(new_valid_liquidity) =
                                    valid_liquidity.checked_sub(*liquidity)
                                {
                                    valid_liquidity = new_valid_liquidity;
                                } else {
                                    valid_liquidity = U256::ZERO;
                                    break;
                                }
                            }
                        }
                        valid_liquidity
                    } else {
                        resolved_amm_pool.liquidity
                    }
                } else {
                    resolved_amm_pool.liquidity
                };

                let usd_tvl_multiplier: u64 = (adjusted_liquidity * U256_1_000_000
                    / resolved_amm_pool.liquidity)
                    .min(U256_1_000_000)
                    .try_into()?;
                let usd_tvl_multiplier = (usd_tvl_multiplier as f64) / 1_000_000.0;

                (
                    resolved_amm_pool.usd_tvl,
                    resolved_amm_pool.usd_tvl * usd_tvl_multiplier,
                )
            }
            CampaignTarget::LiquityV2Debt(ref target) => {
                let collateral = get_nested!(
                    liquity_v2_collaterals,
                    chain_type,
                    chain_id,
                    target.brand,
                    target.collateral
                )
                .with_context(|| format!(
                    "Missing resolved Liquity v2 collateral with address {} for brand {} in chain with type {} and id {}",
                    target.collateral, target.brand, chain_type, chain_id
                ))?;
                (collateral.minted_debt, collateral.minted_debt)
            }
            CampaignTarget::LiquityV2StabilityPool(ref target) => {
                let collateral = get_nested!(
                    liquity_v2_collaterals,
                    chain_type,
                    chain_id,
                    target.brand,
                    target.collateral
                )
                .with_context(|| format!(
                    "Missing resolved Liquity v2 collateral with address {} for brand {} in chain with type {} and id {}",
                    target.collateral, target.brand, chain_type, chain_id
                ))?;

                (
                    collateral.stability_pool_debt,
                    collateral.stability_pool_debt,
                )
            }
            CampaignTarget::GmxV1Liquidity(ref target) => {
                let collaterals = get_nested!(
                    gmx_v1_collaterals,
                    chain_type,
                    chain_id,
                    target.brand
                )
                .with_context(|| format!(
                    "Missing resolved GMX v1 collaterals for brand {} in chain with type {} and id {}",
                    target.brand, chain_type, chain_id
                ))?;

                let mut usd_tvl = 0.0;
                for collateral in collaterals.values() {
                    usd_tvl += collateral.usd_tvl;
                }

                (usd_tvl, usd_tvl)
            }
            CampaignTarget::Empty(_) => (0.0, 0.0),
            CampaignTarget::AaveV3Supply(ref target) => {
                let collateral = get_nested!(
                    aave_v3_collaterals,
                    chain_type,
                    chain_id,
                    target.brand,
                    target.market,
                    target.collateral
                )
                .with_context(|| format!(
                    "Missing resolved Aave v3 collateral for brand {}, market {} and address {} in chain with type {} and id {}",
                    target.brand, target.market, target.collateral, chain_type, chain_id
                ))?;

                (collateral.usd_supply, collateral.usd_supply)
            }
            CampaignTarget::AaveV3Borrow(ref target) => {
                let collateral = get_nested!(
                    aave_v3_collaterals,
                    chain_type,
                    chain_id,
                    target.brand,
                    target.market,
                    target.collateral
                )
                .with_context(|| format!(
                    "Missing resolved Aave v3 collateral for brand {}, market {} and address {} in chain with type {} and id {}",
                    target.brand, target.market, target.collateral, chain_type, chain_id
                ))?;

                (collateral.usd_debt, collateral.usd_debt)
            }
            CampaignTarget::AaveV3NetSupply(ref target) => {
                let usd_net_supply = *get_nested!(
                    aave_v3_net_supplies,
                    chain_type,
                    chain_id,
                    target.brand,
                    target.market,
                    AaveV3UsdNetSupplySelector {
                        address: target.collateral,
                        blacklisted_cross_borrow_collaterals: target.blacklisted_cross_borrow_collaterals.clone()
                    }
                )
                .with_context(|| format!(
                    "Missing resolved Aave v3 USD net supply for brand {}, market {} and collateral {} with cross borrow assets blacklist {} in chain with type {} and id {}, with",
                    target.brand,
                    target.market,
                    target.collateral,
                    chain_type,
                    chain_id,
                    target.blacklisted_cross_borrow_collaterals
                        .iter()
                        .copied()
                        .map(|address| address.to_string())
                        .collect::<Vec<String>>().join(", ")
                ))?;

                (usd_net_supply, usd_net_supply)
            }
            CampaignTarget::AaveV3BridgeAndSupply(ref target) => {
                let collateral = get_nested!(
                    aave_v3_collaterals,
                    chain_type,
                    chain_id,
                    target.aave_v3_brand,
                    target.aave_v3_market,
                    target.aave_v3_collateral
                )
                .with_context(|| format!(
                    "Missing resolved Aave v3 collateral for brand {}, market {} and address {} in chain with type {} and id {}",
                    target.aave_v3_brand, target.aave_v3_market, target.aave_v3_collateral, chain_type, chain_id
                ))?;

                (collateral.usd_supply, collateral.usd_supply)
            }
            CampaignTarget::HoldFungibleAsset(ref target) => {
                let asset = get_nested!(
                    priced_token_with_total_supplies,
                    chain_type,
                    chain_id,
                    target.asset
                )
                .with_context(|| format!(
                    "Missing resolved fungible asset with total supply for address {} in chain with type {} and id {}",
                    target.asset, chain_type, chain_id
                ))?;

                (asset.usd_total_supply, asset.usd_total_supply)
            }
            CampaignTarget::Odyssey(ref target) => {
                let strategy_asset = get_nested!(
                    odyssey_strategy_assets,
                    chain_type,
                    chain_id,
                    target.brand,
                    SerdeNativeI32(target.strategy_id),
                    target.asset
                )
                .with_context(|| format!(
                    "Missing resolved Odyssey strategy asset with address {} for strategy {} and brand {} in chain with type {} and id {}",
                    target.asset, target.strategy_id, target.brand, chain_type, chain_id
                ))?;

                (
                    strategy_asset.usd_total_deposited,
                    strategy_asset.usd_total_deposited,
                )
            }
        };

        let full_duration_seconds: f64 = (campaign.to - campaign.from).as_seconds_f64().abs();
        let full_duration_days = full_duration_seconds / F64_SECONDS_IN_DAY;

        let bundle = match campaign.distributables {
            MeasurableDistributables::Rewards(rewards) => {
                let mut distributable_usd_prices = HashMap::new();
                let mut rewards_usd_value = 0.0;

                for reward in rewards {
                    let asset = reward.asset;
                    let resolved_reward = get_nested!(priced_tokens, chain_type, chain_id, asset).with_context(|| {
                        format!(
                            "Missing resolved reward in chain with type {chain_type} and id {chain_id} with address {asset}"
                        )
                    })?;
                    let humanized_amount: f64 =
                        format_units(reward.amount, resolved_reward.decimals as u8)?.parse()?;

                    distributable_usd_prices.insert(reward.id, resolved_reward.usd_price);
                    rewards_usd_value += humanized_amount * resolved_reward.usd_price;
                }

                let daily_usd_rewards = rewards_usd_value / full_duration_days;

                let apr = if apr_adjusted_usd_tvl == 0.0 {
                    MAX_APR
                } else {
                    if let Some(kpi) = &campaign
                        .specification
                        .as_ref()
                        .and_then(|specification| specification.kpi.as_ref())
                    {
                        match kpi.goal {
                            KpiGoal::RangePoolTvl {
                                lower_usd_target,
                                upper_usd_target,
                            } => {
                                let total_range = upper_usd_target - lower_usd_target;
                                let reached_range = apr_adjusted_usd_tvl - lower_usd_target;
                                let goal_reached_percentage = reached_range / total_range;
                                let minimum_payout_percentage =
                                    kpi.minimum_payout_percentage.unwrap_or(0.0);
                                let kpi_bound_percentage = 1.0 - minimum_payout_percentage;
                                let kpi_reached_percentage =
                                    kpi_bound_percentage * goal_reached_percentage.clamp(0.0, 1.0);
                                let distributable_percentage =
                                    minimum_payout_percentage + kpi_reached_percentage;
                                rewards_usd_value *= distributable_percentage;
                            }
                        }
                    }

                    let rewards_tvl_ratio = rewards_usd_value / apr_adjusted_usd_tvl;

                    let year_multiplier = F64_SECONDS_IN_YEAR / full_duration_seconds;

                    rewards_tvl_ratio * year_multiplier * F64_100
                };

                ApiDataBundle {
                    chain_type,
                    chain_id,
                    id,
                    apr: Some(apr),
                    usd_tvl: total_usd_tvl,
                    daily_usd_rewards: Some(daily_usd_rewards),
                    daily_points_per_1k: None,
                    distributable_usd_prices,
                }
            }
            MeasurableDistributables::FixedPoints(amount) => {
                let humanized_points = humanize_u256(amount, 18).with_context(|| format!("Could not humanize points for campaign with id {id} in chain with type {chain_type} and id {chain_id}"))?;

                ApiDataBundle {
                    chain_type,
                    chain_id,
                    id,
                    apr: None,
                    usd_tvl: total_usd_tvl,
                    daily_usd_rewards: None,
                    daily_points_per_1k: Some(
                        (humanized_points * 1000.0) / (full_duration_days * apr_adjusted_usd_tvl),
                    ),
                    distributable_usd_prices: HashMap::new(),
                }
            }
        };

        bundles.push(bundle);
    }

    let bundles_len = bundles.len();

    tracing::info!("Refreshing API datas for {bundles_len} campaigns");
    params.db.store_api_data(bundles).await?;
    tracing::info!("Refreshed API datas for {bundles_len} campaigns");

    Ok(())
}
