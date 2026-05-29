use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use alloy::primitives::{B256, U256, utils::format_units};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::http::ApiError;
use metrom_commons::{
    constants::{F64_SECONDS_IN_YEAR, MAX_APR, U256_1_000_000},
    get_nested, nested_entry_or_default,
    types::{
        address::Address,
        amm_pool_id::AmmPoolId,
        campaign_target::CampaignTarget,
        chain_type::ChainType,
        serde::SerdeNativeI32,
        specification::{Distribution, KpiGoal},
    },
    utils::humanize_u256,
};
use metrom_resolver_commons::{
    AaveV3UsdNetSupplySelector, AprData, CampaignAprData, CampaignAprDataSelector,
    DistributableData, TickRange,
};
use moka::future::Cache;

use crate::resolvers::{
    aave_v3::AaveV3Resolver, addresses::AddressesResolver, amms::AmmResolver,
    coingecko::CoingeckoResolver, covalent::CovalentResolver, defillama::DefiLlamaResolver,
    erc4626::Erc4626Resolver, gmx_v1::GmxV1Resolver, liquity_v2::LiquityV2Resolver,
    odyssey::OdysseyResolver, prices::PricesResolver, tokens::TokensResolver,
};

const F64_SECONDS_IN_DAY: f64 = 86_400.0;
const F64_100: f64 = 100.0;

#[derive(Clone)]
pub struct CacheableCampaignAprData {
    data: CampaignAprData,
    distributable_datas: HashMap<Address, DistributableData>,
}

pub struct AprDataResolver {
    chain_type: ChainType,
    chain_id: i32,
    cache: Cache<B256, CacheableCampaignAprData>,
}

impl AprDataResolver {
    pub fn new(chain_type: ChainType, chain_id: i32, cache_ttl: Duration) -> Self {
        Self {
            chain_type,
            chain_id,
            cache: Cache::builder().time_to_live(cache_ttl).build(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn resolve_apr_data(
        &self,
        selector: HashMap<B256, CampaignAprDataSelector>,
        chain_adapter_client: &ChainAdapterClient,
        tokens_resolver: &TokensResolver,
        coingecko_resolver: &CoingeckoResolver,
        defillama_resolver: &DefiLlamaResolver,
        covalent_resolver: &CovalentResolver,
        prices_resolver: &PricesResolver,
        amm_resolver: &AmmResolver,
        liquity_v2_resolver: &LiquityV2Resolver,
        gmx_v1_resolver: &GmxV1Resolver,
        aave_v3_resolver: &AaveV3Resolver,
        odyssey_resolver: &OdysseyResolver,
        erc4626_resolver: &Erc4626Resolver,
        addresses_resolver: &AddressesResolver,
    ) -> Result<AprData, ApiError> {
        let mut resolved = AprData::default();

        if selector.is_empty() {
            return Ok(resolved);
        }

        let mut unresolved_apr_data: HashMap<B256, CampaignAprDataSelector> = HashMap::new();
        for (campaign_id, apr_data_selector) in selector {
            if let Some(cached_apr_data) = self.cache.get(&campaign_id).await {
                resolved
                    .by_campaign
                    .insert(campaign_id, cached_apr_data.data);
                resolved
                    .distributable_datas
                    .extend(cached_apr_data.distributable_datas);
            } else {
                unresolved_apr_data.insert(campaign_id, apr_data_selector);
            }
        }

        if unresolved_apr_data.is_empty() {
            return Ok(resolved);
        }

        #[derive(Default)]
        struct ResolverSelectors {
            priced_tokens: HashSet<Address>,
            priced_tokens_with_total_supplies: HashSet<Address>,
            amm_pools_with_tvl: HashSet<AmmPoolId>,
            liquity_v2_collaterals: HashMap<String, HashSet<Address>>,
            gmx_v1_collaterals: HashMap<String, HashSet<Address>>,
            amm_pool_liquidities_by_addresses: HashMap<AmmPoolId, HashSet<Address>>,
            amm_pool_liquidities_in_ranges: HashMap<AmmPoolId, HashSet<TickRange>>,
            aave_v3_collaterals: HashMap<String, HashMap<Address, HashSet<Address>>>,
            aave_v3_usd_net_supplies:
                HashMap<String, HashMap<Address, HashSet<AaveV3UsdNetSupplySelector>>>,
            odyssey_strategy_assets: HashMap<String, HashMap<SerdeNativeI32, HashSet<Address>>>,
            erc4626_vaults: HashMap<String, HashSet<Address>>,
            erc4626_vault_holders: HashMap<String, HashSet<Address>>,
        }

        let mut selectors = ResolverSelectors::default();
        for selector in unresolved_apr_data.values() {
            for distributable in &selector.distributables {
                if !distributable.asset.is_zero() {
                    selectors.priced_tokens.insert(distributable.asset);
                }
            }

            match selector.target {
                CampaignTarget::AmmPoolLiquidity(ref target) => {
                    selectors.amm_pools_with_tvl.insert(target.pool);

                    if let Some(price_range) = selector
                        .specification
                        .as_ref()
                        .and_then(|specification| specification.price_range.as_ref())
                    {
                        nested_entry_or_default!(
                            selectors.amm_pool_liquidities_in_ranges,
                            target.pool
                        )
                        .insert(TickRange {
                            from: price_range.from,
                            to: price_range.to,
                        });
                    }

                    if let Some(ref specification) = selector.specification {
                        let selector = nested_entry_or_default!(
                            selectors.amm_pool_liquidities_by_addresses,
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
                CampaignTarget::LiquityV2Debt(ref target) => {
                    nested_entry_or_default!(
                        selectors.liquity_v2_collaterals,
                        target.0.brand.clone()
                    )
                    .insert(target.0.collateral);
                }
                CampaignTarget::LiquityV2StabilityPool(ref target) => {
                    nested_entry_or_default!(
                        selectors.liquity_v2_collaterals,
                        target.0.brand.clone()
                    )
                    .insert(target.0.collateral);
                }
                CampaignTarget::GmxV1Liquidity(ref target) => {
                    selectors
                        .gmx_v1_collaterals
                        .insert(target.brand.clone(), HashSet::new());
                }
                CampaignTarget::Empty(_) => {
                    // do nothing
                }
                CampaignTarget::AaveV3Supply(ref target) => {
                    nested_entry_or_default!(
                        selectors.aave_v3_collaterals,
                        target.0.brand.clone(),
                        target.0.market
                    )
                    .insert(target.0.collateral);
                }
                CampaignTarget::AaveV3Borrow(ref target) => {
                    nested_entry_or_default!(
                        selectors.aave_v3_collaterals,
                        target.0.brand.clone(),
                        target.0.market
                    )
                    .insert(target.0.collateral);
                }
                CampaignTarget::AaveV3NetSupply(ref target) => {
                    nested_entry_or_default!(
                        selectors.aave_v3_collaterals,
                        target.brand.clone(),
                        target.market
                    )
                    .insert(target.collateral);
                    nested_entry_or_default!(
                        selectors.aave_v3_usd_net_supplies,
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
                CampaignTarget::HoldFungibleAsset(ref target) => {
                    selectors
                        .priced_tokens_with_total_supplies
                        .insert(target.asset);
                }
                CampaignTarget::Odyssey(ref target) => {
                    nested_entry_or_default!(
                        selectors.odyssey_strategy_assets,
                        target.brand.clone(),
                        SerdeNativeI32(target.strategy_id)
                    )
                    .insert(target.asset);
                }
                CampaignTarget::Erc4626Vault(ref target) => {
                    nested_entry_or_default!(selectors.erc4626_vaults, target.brand.clone())
                        .insert(target.vault);

                    if let Some(ref specification) = selector.specification
                        && (specification.whitelist.is_some() || specification.blacklist.is_some())
                    {
                        nested_entry_or_default!(
                            selectors.erc4626_vault_holders,
                            target.brand.clone()
                        )
                        .insert(target.vault);
                    }
                }
            }
        }

        macro_rules! timed {
            ($label:literal, $fut:expr) => {
                async {
                    tracing::info!(
                        sub_resolver = $label,
                        chain_type = %self.chain_type,
                        chain_id = self.chain_id,
                        "apr_data sub-resolver start",
                    );
                    let start = Instant::now();
                    let result = $fut.await;
                    tracing::info!(
                        sub_resolver = $label,
                        chain_type = %self.chain_type,
                        chain_id = self.chain_id,
                        elapsed_ms = start.elapsed().as_millis() as u64,
                        ok = result.is_ok(),
                        "apr_data sub-resolver done",
                    );
                    result
                }
            };
        }

        macro_rules! unwrap_or_warn {
            ($label:literal, $result:expr) => {
                match $result {
                    Ok(value) => value,
                    Err(err) => {
                        tracing::warn!(
                            sub_resolver = $label,
                            chain_type = %self.chain_type,
                            chain_id = self.chain_id,
                            "apr_data sub-resolver failed, downstream campaigns relying on it will be skipped: {err:?}",
                        );
                        Default::default()
                    }
                }
            };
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
            erc4626_vaults,
            erc4626_holder_shares,
        ) = futures::join!(
            timed!(
                "tokens.resolve_priced",
                tokens_resolver.resolve_priced(
                    selectors.priced_tokens,
                    chain_adapter_client,
                    coingecko_resolver,
                    defillama_resolver,
                    covalent_resolver,
                    prices_resolver,
                )
            ),
            timed!(
                "tokens.resolve_priced_with_usd_total_supply",
                tokens_resolver.resolve_priced_with_usd_total_supply(
                    selectors.priced_tokens_with_total_supplies,
                    chain_adapter_client,
                    coingecko_resolver,
                    defillama_resolver,
                    covalent_resolver,
                    prices_resolver,
                )
            ),
            timed!(
                "amm.resolve_pools",
                amm_resolver.resolve_pools(
                    selectors.amm_pools_with_tvl,
                    coingecko_resolver,
                    prices_resolver,
                    true,
                    true
                )
            ),
            timed!(
                "amm.resolve_active_ticks_and_liquidities_in_ranges",
                amm_resolver.resolve_active_ticks_and_liquidities_in_ranges(
                    selectors.amm_pool_liquidities_in_ranges
                )
            ),
            timed!(
                "liquity_v2.resolve_collaterals",
                liquity_v2_resolver.resolve_collaterals(
                    selectors.liquity_v2_collaterals,
                    coingecko_resolver,
                    defillama_resolver,
                    covalent_resolver,
                    prices_resolver,
                    tokens_resolver,
                    chain_adapter_client,
                )
            ),
            timed!(
                "gmx_v1.resolve_collaterals",
                gmx_v1_resolver.resolve_collaterals(
                    selectors.gmx_v1_collaterals,
                    coingecko_resolver,
                    defillama_resolver,
                    covalent_resolver,
                    prices_resolver,
                    tokens_resolver,
                    chain_adapter_client,
                )
            ),
            timed!(
                "amm.resolve_liquidities_by_addresses",
                amm_resolver
                    .resolve_liquidities_by_addresses(selectors.amm_pool_liquidities_by_addresses)
            ),
            timed!(
                "aave_v3.resolve_collaterals",
                aave_v3_resolver.resolve_collaterals(
                    selectors.aave_v3_collaterals,
                    coingecko_resolver,
                    defillama_resolver,
                    covalent_resolver,
                    prices_resolver,
                    tokens_resolver,
                    chain_adapter_client,
                )
            ),
            timed!(
                "aave_v3.resolve_usd_net_supplies",
                aave_v3_resolver.resolve_usd_net_supplies(
                    selectors.aave_v3_usd_net_supplies,
                    coingecko_resolver,
                    defillama_resolver,
                    covalent_resolver,
                    prices_resolver,
                    tokens_resolver,
                    chain_adapter_client,
                )
            ),
            timed!(
                "odyssey.resolve_strategy_assets",
                odyssey_resolver.resolve_strategy_assets(
                    selectors.odyssey_strategy_assets,
                    coingecko_resolver,
                    defillama_resolver,
                    covalent_resolver,
                    prices_resolver,
                    tokens_resolver,
                    chain_adapter_client,
                )
            ),
            timed!(
                "erc4626.resolve_vaults",
                erc4626_resolver.resolve_vaults(selectors.erc4626_vaults)
            ),
            timed!(
                "erc4626.resolve_vault_holder_shares",
                erc4626_resolver.resolve_vault_holder_shares(
                    chain_adapter_client,
                    addresses_resolver,
                    selectors.erc4626_vault_holders,
                )
            ),
        );

        let priced_tokens = unwrap_or_warn!("tokens.resolve_priced", priced_tokens);
        let priced_token_with_total_supplies = unwrap_or_warn!(
            "tokens.resolve_priced_with_usd_total_supply",
            priced_token_with_total_supplies
        );
        let amm_pools_with_tvl_and_liquidity =
            unwrap_or_warn!("amm.resolve_pools", amm_pools_with_tvl_and_liquidity);
        let liquidities_in_range = unwrap_or_warn!(
            "amm.resolve_active_ticks_and_liquidities_in_ranges",
            liquidities_in_range
        );
        let liquity_v2_collaterals =
            unwrap_or_warn!("liquity_v2.resolve_collaterals", liquity_v2_collaterals);
        let gmx_v1_collaterals =
            unwrap_or_warn!("gmx_v1.resolve_collaterals", gmx_v1_collaterals);
        let liquidities_by_addresses = unwrap_or_warn!(
            "amm.resolve_liquidities_by_addresses",
            liquidities_by_addresses
        );
        let aave_v3_collaterals =
            unwrap_or_warn!("aave_v3.resolve_collaterals", aave_v3_collaterals);
        let aave_v3_net_supplies =
            unwrap_or_warn!("aave_v3.resolve_usd_net_supplies", aave_v3_net_supplies);
        let odyssey_strategy_assets = unwrap_or_warn!(
            "odyssey.resolve_strategy_assets",
            odyssey_strategy_assets
        );
        let erc4626_vaults = unwrap_or_warn!("erc4626.resolve_vaults", erc4626_vaults);
        let erc4626_holder_shares = unwrap_or_warn!(
            "erc4626.resolve_vault_holder_shares",
            erc4626_holder_shares
        );

        'outer: for (campaign_id, selector) in unresolved_apr_data {
            let (total_usd_tvl, apr_adjusted_usd_tvl) = match selector.target {
                CampaignTarget::AmmPoolLiquidity(ref target) => {
                    let pool_id = target.pool;
                    let resolved_amm_pool = match get_nested!(
                        amm_pools_with_tvl_and_liquidity,
                        pool_id
                    ) {
                        Some(resolved) => resolved,
                        None => {
                            tracing::warn!(
                                "Missing resolved AMM pool in chain with type {}, id {} for pool {}, skipping",
                                self.chain_type,
                                self.chain_id,
                                pool_id,
                            );
                            continue 'outer;
                        }
                    };

                    let resolved_amm_pool_liquidity = resolved_amm_pool.liquidity.unwrap();
                    let resolved_amm_pool_usd_tvl = resolved_amm_pool.usd_tvl.unwrap();

                    let adjusted_liquidity = if let Some(ref specification) = selector.specification
                    {
                        if let Some(ref price_range) = specification.price_range {
                            if let Some(range_liquidity) = get_nested!(
                                liquidities_in_range,
                                pool_id,
                                TickRange {
                                    from: price_range.from,
                                    to: price_range.to
                                }
                            ) {
                                range_liquidity.liquidity_in_range.liquidity
                            } else {
                                resolved_amm_pool_liquidity
                            }
                        } else if let Some(ref whitelist) = specification.whitelist {
                            let mut valid_liquidity = U256::ZERO;
                            for address in whitelist {
                                if let Some(liquidity) =
                                    get_nested!(liquidities_by_addresses, pool_id, address)
                                {
                                    valid_liquidity += liquidity;
                                }
                            }
                            valid_liquidity
                        } else if let Some(ref blacklist) = specification.blacklist {
                            let mut valid_liquidity = resolved_amm_pool_liquidity;
                            for address in blacklist {
                                if let Some(liquidity) =
                                    get_nested!(liquidities_by_addresses, pool_id, address)
                                {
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
                            resolved_amm_pool_liquidity
                        }
                    } else {
                        resolved_amm_pool_liquidity
                    };

                    let usd_tvl_multiplier: u64 = (adjusted_liquidity * U256_1_000_000
                        / resolved_amm_pool_liquidity)
                        .min(U256_1_000_000)
                        .try_into()
                        .unwrap();
                    let usd_tvl_multiplier = (usd_tvl_multiplier as f64) / 1_000_000.0;

                    (
                        resolved_amm_pool_usd_tvl,
                        resolved_amm_pool_usd_tvl * usd_tvl_multiplier,
                    )
                }
                CampaignTarget::LiquityV2Debt(ref target) => {
                    let collateral = match get_nested!(
                        liquity_v2_collaterals,
                        target.0.brand.clone(),
                        target.0.collateral
                    ) {
                        Some(resolved) => resolved,
                        None => {
                            tracing::warn!(
                                "Missing resolved Liquity v2 collaterals in chain with type {}, id {}, for brand {} and collateral {}, skipping",
                                self.chain_type,
                                self.chain_id,
                                target.0.brand,
                                target.0.collateral,
                            );
                            continue 'outer;
                        }
                    };

                    (collateral.minted_debt, collateral.minted_debt)
                }
                CampaignTarget::LiquityV2StabilityPool(ref target) => {
                    let collateral = match get_nested!(
                        liquity_v2_collaterals,
                        target.0.brand,
                        target.0.collateral
                    ) {
                        Some(resolved) => resolved,
                        None => {
                            tracing::warn!(
                                "Missing resolved Liquity v2 collaterals in chain with type {}, id {}, for brand {} and collateral {}, skipping",
                                self.chain_type,
                                self.chain_id,
                                target.0.brand,
                                target.0.collateral,
                            );
                            continue 'outer;
                        }
                    };

                    (
                        collateral.stability_pool_debt,
                        collateral.stability_pool_debt,
                    )
                }
                CampaignTarget::GmxV1Liquidity(ref target) => {
                    let collaterals = match get_nested!(gmx_v1_collaterals, target.brand) {
                        Some(resolved) => resolved,
                        None => {
                            tracing::warn!(
                                "Missing resolved GMX v1 collaterals in chain with type {}, id {}, for brand {}, skipping",
                                self.chain_type,
                                self.chain_id,
                                target.brand
                            );
                            continue 'outer;
                        }
                    };

                    let mut usd_tvl = 0.0;
                    for collateral in collaterals.values() {
                        usd_tvl += collateral.usd_tvl;
                    }

                    (usd_tvl, usd_tvl)
                }
                CampaignTarget::Empty(_) => (0.0, 0.0),
                CampaignTarget::AaveV3Supply(ref target) => {
                    let collateral = match get_nested!(
                        aave_v3_collaterals,
                        target.0.brand,
                        target.0.market,
                        target.0.collateral
                    ) {
                        Some(resolved) => resolved,
                        None => {
                            tracing::warn!(
                                "Missing resolved Aave v3 collaterals in chain with type {}, id {}, for brand {}, market {} and collateral {}, skipping",
                                self.chain_type,
                                self.chain_id,
                                target.0.brand,
                                target.0.market,
                                target.0.collateral,
                            );
                            continue 'outer;
                        }
                    };

                    (collateral.usd_supply, collateral.usd_supply)
                }
                CampaignTarget::AaveV3Borrow(ref target) => {
                    let collateral = match get_nested!(
                        aave_v3_collaterals,
                        target.0.brand,
                        target.0.market,
                        target.0.collateral
                    ) {
                        Some(resolved) => resolved,
                        None => {
                            tracing::warn!(
                                "Missing resolved Aave v3 collaterals in chain with type {}, id {}, for brand {} and collateral {}, skipping",
                                self.chain_type,
                                self.chain_id,
                                target.0.brand,
                                target.0.collateral,
                            );
                            continue 'outer;
                        }
                    };

                    (collateral.usd_debt, collateral.usd_debt)
                }
                CampaignTarget::AaveV3NetSupply(ref target) => {
                    let usd_net_supply = match get_nested!(
                        aave_v3_net_supplies,
                        target.brand,
                        target.market,
                        AaveV3UsdNetSupplySelector {
                            address: target.collateral,
                            blacklisted_cross_borrow_collaterals: target
                                .blacklisted_cross_borrow_collaterals
                                .clone()
                        }
                    ) {
                        Some(resolved) => *resolved,
                        None => {
                            tracing::warn!(
                                "Missing resolved Aave v3 USD net supply in chain with type {}, id {}, for brand {} and market {}, skipping",
                                self.chain_type,
                                self.chain_id,
                                target.brand,
                                target.market,
                            );
                            continue 'outer;
                        }
                    };

                    (usd_net_supply, usd_net_supply)
                }
                CampaignTarget::HoldFungibleAsset(ref target) => {
                    let asset = match get_nested!(priced_token_with_total_supplies, target.asset) {
                        Some(resolved) => resolved,
                        None => {
                            tracing::warn!(
                                "Missing resolved token with total supply collaterals in chain with type {}, id {}, for token {}, skipping",
                                self.chain_type,
                                self.chain_id,
                                target.asset,
                            );
                            continue 'outer;
                        }
                    };

                    (asset.usd_total_supply, asset.usd_total_supply)
                }
                CampaignTarget::Odyssey(ref target) => {
                    let strategy_asset = match get_nested!(
                        odyssey_strategy_assets,
                        target.brand,
                        SerdeNativeI32(target.strategy_id),
                        target.asset
                    ) {
                        Some(resolved) => resolved,
                        None => {
                            tracing::warn!(
                                "Missing resolved Odyssey strategy assets in chain with type {}, id {}, for brand {}, strategy id {}, asset {}, skipping",
                                self.chain_type,
                                self.chain_id,
                                target.brand,
                                target.strategy_id,
                                target.asset,
                            );
                            continue 'outer;
                        }
                    };

                    (
                        strategy_asset.usd_total_deposited,
                        strategy_asset.usd_total_deposited,
                    )
                }
                CampaignTarget::Erc4626Vault(ref target) => {
                    let total_usd_tvl = match get_nested!(
                        erc4626_vaults,
                        target.brand,
                        target.vault
                    ) {
                        Some(resolved) => resolved.usd_tvl,
                        None => {
                            tracing::warn!(
                                "Missing resolved ERC-4626 vault in chain with type {}, id {}, for brand {} and vault {}, skipping",
                                self.chain_type,
                                self.chain_id,
                                target.brand,
                                target.vault,
                            );
                            continue 'outer;
                        }
                    };

                    let whitelist = selector
                        .specification
                        .as_ref()
                        .and_then(|s| s.whitelist.as_ref());
                    let blacklist = selector
                        .specification
                        .as_ref()
                        .and_then(|s| s.blacklist.as_ref());

                    let apr_adjusted_usd_tvl = if whitelist.is_none() && blacklist.is_none() {
                        total_usd_tvl
                    } else {
                        let holders = match get_nested!(
                            erc4626_holder_shares,
                            target.brand,
                            target.vault
                        ) {
                            Some(holders) => holders,
                            None => {
                                tracing::warn!(
                                    "Missing resolved ERC-4626 vault holder shares in chain with type {}, id {}, for brand {} and vault {}, skipping",
                                    self.chain_type,
                                    self.chain_id,
                                    target.brand,
                                    target.vault,
                                );
                                continue 'outer;
                            }
                        };

                        let total_shares: U256 = holders.values().copied().sum();
                        if total_shares.is_zero() {
                            0.0
                        } else {
                            let effective_shares = if let Some(whitelist) = whitelist {
                                let mut acc = U256::ZERO;
                                for address in whitelist {
                                    if let Some(balance) = holders.get(address) {
                                        acc += *balance;
                                    }
                                }
                                acc
                            } else {
                                let mut acc = total_shares;
                                if let Some(blacklist) = blacklist {
                                    for address in blacklist {
                                        if let Some(balance) = holders.get(address) {
                                            acc = acc.checked_sub(*balance).unwrap_or(U256::ZERO);
                                        }
                                    }
                                }
                                acc
                            };

                            let multiplier_ppm: u64 = (effective_shares * U256_1_000_000
                                / total_shares)
                                .min(U256_1_000_000)
                                .try_into()
                                .unwrap();
                            total_usd_tvl * (multiplier_ppm as f64) / 1_000_000.0
                        }
                    };

                    (total_usd_tvl, apr_adjusted_usd_tvl)
                }
            };

            let full_duration_seconds: f64 = (selector.to - selector.from).as_seconds_f64().abs();
            let full_duration_days = full_duration_seconds / F64_SECONDS_IN_DAY;

            if let Some(distributable) = selector.distributables.first()
                && distributable.asset.is_zero()
            {
                // points campaign

                let humanized_points = match humanize_u256(distributable.amount, 18) {
                    Ok(resolved) => resolved,
                    Err(err) => {
                        tracing::warn!(
                            "Could not humanize distributable amount {} for campaign with id {} in chain with type {}, id {}: skipping - {:?}",
                            distributable.amount,
                            campaign_id,
                            self.chain_type,
                            self.chain_id,
                            err
                        );
                        continue 'outer;
                    }
                };

                let apr_data = CampaignAprData {
                    apr: None,
                    total_usd_tvl,
                    apr_adjusted_usd_tvl,
                    daily_usd_rewards: None,
                    daily_points_per_1k: Some(
                        (humanized_points * 1000.0) / (full_duration_days * apr_adjusted_usd_tvl),
                    ),
                };

                resolved.by_campaign.insert(campaign_id, apr_data.clone());
                self.cache
                    .insert(
                        campaign_id,
                        CacheableCampaignAprData {
                            data: apr_data,
                            distributable_datas: HashMap::new(),
                        },
                    )
                    .await;
            } else {
                // token campaign

                let mut rewards_usd_value = 0.0;

                let mut distributable_datas = HashMap::new();
                for distributable in selector.distributables {
                    let asset = distributable.asset;
                    let resolved_reward = match get_nested!(priced_tokens, asset) {
                        Some(resolved) => resolved,
                        None => {
                            tracing::warn!(
                                "Could not find priced token with address {} for campaign with id {} in chain with type {}, id {}: skipping",
                                asset,
                                campaign_id,
                                self.chain_type,
                                self.chain_id
                            );
                            continue 'outer;
                        }
                    };
                    let humanized_amount = match format_units(
                        distributable.amount,
                        resolved_reward.decimals as u8,
                    ) {
                        Ok(resolved) => resolved,
                        Err(err) => {
                            tracing::warn!(
                                "Could not humanize distributable amount {} for campaign with id {} in chain with type {}, id {}: skipping - {:?}",
                                distributable.amount,
                                campaign_id,
                                self.chain_type,
                                self.chain_id,
                                err
                            );
                            continue 'outer;
                        }
                    };
                    let humanized_amount: f64 = match humanized_amount.parse() {
                        Ok(resolved) => resolved,
                        Err(err) => {
                            tracing::warn!(
                                "Could not parse distributable amount {} for campaign with id {} in chain with type {}, id {}: skipping - {:?}",
                                humanized_amount,
                                campaign_id,
                                self.chain_type,
                                self.chain_id,
                                err
                            );
                            continue 'outer;
                        }
                    };

                    distributable_datas.insert(
                        asset,
                        DistributableData {
                            usd_price: resolved_reward.usd_price,
                            decimals: resolved_reward.decimals,
                        },
                    );
                    rewards_usd_value += humanized_amount * resolved_reward.usd_price;
                }

                let daily_usd_rewards = rewards_usd_value / full_duration_days;

                let apr = if apr_adjusted_usd_tvl == 0.0 {
                    MAX_APR
                } else {
                    if let Some(distribution) = &selector
                        .specification
                        .as_ref()
                        .and_then(|specification| specification.distribution.as_ref())
                    {
                        match distribution {
                            Distribution::Kpi(kpi) => match kpi.goal {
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
                                    let kpi_reached_percentage = kpi_bound_percentage
                                        * goal_reached_percentage.clamp(0.0, 1.0);
                                    let distributable_percentage =
                                        minimum_payout_percentage + kpi_reached_percentage;
                                    rewards_usd_value *= distributable_percentage;
                                }
                            },
                            Distribution::Fixed(_) | Distribution::Variable => {}
                        }
                    }

                    let rewards_tvl_ratio = rewards_usd_value / apr_adjusted_usd_tvl;

                    let year_multiplier = F64_SECONDS_IN_YEAR / full_duration_seconds;

                    rewards_tvl_ratio * year_multiplier * F64_100
                };

                let apr_data = CampaignAprData {
                    apr: Some(apr),
                    total_usd_tvl,
                    apr_adjusted_usd_tvl,
                    daily_usd_rewards: Some(daily_usd_rewards),
                    daily_points_per_1k: None,
                };

                resolved.by_campaign.insert(campaign_id, apr_data.clone());
                resolved
                    .distributable_datas
                    .extend(distributable_datas.clone());
                self.cache
                    .insert(
                        campaign_id,
                        CacheableCampaignAprData {
                            data: apr_data,
                            distributable_datas,
                        },
                    )
                    .await;
            };
        }

        Ok(resolved)
    }
}
