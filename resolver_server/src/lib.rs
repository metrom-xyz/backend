mod db;
mod resolvers;
mod routes;
mod types;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::{
    clients::{coingecko::CoingeckoClient, defillama::DefiLlamaClient},
    types::{ByChainTypeAndId, chain_type::ChainType},
    warp::{handle_rejection, trace_route},
};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_commons::{ResolveAmmPoolsQuery, ResolveTokensQuery};
use resolvers::{gmx_v1::GmxV1Resolver, liquity_v2::LiquityV2Resolver};
use warp::Filter;

use crate::{
    db::Db,
    resolvers::{
        aave_v3::AaveV3Resolver, addresses::AddressesResolver, amms::AmmResolver,
        apr_data::AprDataResolver, coingecko::CoingeckoResolver, defillama::DefiLlamaResolver,
        erc4626_vaults::Erc4626VaultsResolver, odyssey::OdysseyResolver, prices::PricesResolver,
        tokens::TokensResolver,
    },
    types::{CallContext, ChainCallContext, Config, Resolvers},
};

const MAX_BODY_SIZE_BYTES: u64 = 1024 * 32;
const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(20);

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    tracing::info!("Connecting to database");
    let db = Arc::new(
        Db::connect(config.db.connection_string, config.db.ca_certificate_path)
            .await
            .expect("Could not connect to the database"),
    );

    let prices_cache_ttl = Duration::from_secs(config.caching.pricing_cache_duration_seconds);
    let tvl_cache_ttl = Duration::from_secs(config.caching.tvl_cache_duration_seconds);
    let liquidity_cache_ttl = Duration::from_secs(config.caching.liquidity_cache_duration_seconds);
    let liquity_v2_collaterals_cache_ttl =
        Duration::from_secs(config.caching.liquity_v2_collaterals_cache_duration_seconds);
    let gmx_v1_collaterals_cache_ttl =
        Duration::from_secs(config.caching.gmx_v1_collaterals_cache_duration_seconds);
    let aave_v3_collaterals_cache_ttl =
        Duration::from_secs(config.caching.aave_v3_collaterals_cache_duration_seconds);
    let aave_v3_usd_net_supplies_cache_ttl = Duration::from_secs(
        config
            .caching
            .aave_v3_usd_net_supplies_cache_duration_seconds,
    );
    let token_usd_price_and_total_supply_cache_ttl =
        Duration::from_secs(config.caching.token_usd_price_and_total_supply_cache_ttl);
    let odyssey_strategy_assets_cache_ttl =
        Duration::from_secs(config.caching.odyssey_strategy_assets_cache_ttl);
    let erc4626_vaults_cache_ttl =
        Duration::from_secs(config.caching.erc4626_vaults_cache_ttl);

    let coingecko_client = CoingeckoClient::new(config.coingecko_api_key)
        .expect("Could not instantiate Coingecko client");
    let defillama_client = DefiLlamaClient::new().expect("Could not instantiate DefiLlama client");

    let mut base_token_coingecko_ids = HashSet::new();
    let mut defillama_chain_ids: ByChainTypeAndId<String> = HashMap::new();
    let mut call_context: ByChainTypeAndId<ChainCallContext> = HashMap::new();
    for (chain_type, chains) in config.chains {
        for (chain_id, chain_config) in chains.configs {
            base_token_coingecko_ids.extend(chain_config.base_tokens.values().cloned());

            if let Some(defillama_id) = chain_config.defillama_id {
                defillama_chain_ids
                    .entry(chain_type)
                    .or_default()
                    .insert(chain_id, defillama_id);
            }

            let mut data_sources_builder = DataSourcesRegistry::builder();

            for (dex, config) in chain_config.data_sources.dexes {
                data_sources_builder
                    .with_dex(chain_type, chain_id, dex, config)
                    .await
                    .expect("Could not add dex data source");
            }

            for (brand, source) in chain_config.data_sources.liquity_v2s {
                data_sources_builder
                    .with_liquity_v2(chain_type, chain_id, brand, source)
                    .expect("Could not add Liquity v2 data source");
            }

            for (brand, source) in chain_config.data_sources.gmx_v1s {
                data_sources_builder
                    .with_gmx_v1(chain_type, chain_id, brand, source)
                    .expect("Could not add GMX v1 data source");
            }

            for (brand, source) in chain_config.data_sources.aave_v3s {
                data_sources_builder
                    .with_aave_v3(chain_type, chain_id, brand, source)
                    .await
                    .expect("Could not add Aave v3 data source");
            }

            if let Some(source) = chain_config.data_sources.fungible_assets {
                data_sources_builder
                    .with_fungible_assets(chain_type, chain_id, source)
                    .await
                    .expect("Could not add fungible assets data source");
            }

            if let Some(sources) = chain_config.data_sources.multisigs {
                for source in sources {
                    data_sources_builder
                        .with_multisigs(chain_type, chain_id, source)
                        .await
                        .expect("Could not add multisigs data source");
                }
            }

            for (brand, source) in chain_config.data_sources.erc4626_vaults {
                data_sources_builder
                    .with_erc4626_vault(chain_type, chain_id, brand, source)
                    .expect("Could not add ERC-4626 vault data source");
            }

            for (brand, source) in chain_config.data_sources.odysseys {
                data_sources_builder
                    .with_odyssey(chain_type, chain_id, brand, source)
                    .expect("Could not add Odyssey data source");
            }

            let data_sources = Arc::new(data_sources_builder.build());

            let amm_resolver = AmmResolver::new(
                chain_type,
                chain_id,
                db.clone(),
                data_sources.clone(),
                chain_config.base_tokens.keys().copied().collect(),
                prices_cache_ttl,
                tvl_cache_ttl,
                liquidity_cache_ttl,
                chain_config.pricing.minimum_base_token_usd_liquidity,
            );

            let prices_resolver = PricesResolver::new(
                chain_type,
                chain_id,
                prices_cache_ttl,
                chain_config.base_tokens,
                data_sources.clone(),
            );

            let liquity_v2_resolver = LiquityV2Resolver::new(
                chain_type,
                chain_id,
                liquity_v2_collaterals_cache_ttl,
                data_sources.clone(),
            );

            let gmx_v1_resolver = GmxV1Resolver::new(
                chain_type,
                chain_id,
                gmx_v1_collaterals_cache_ttl,
                data_sources.clone(),
            );

            let aave_v3_resolver = AaveV3Resolver::new(
                chain_type,
                chain_id,
                aave_v3_collaterals_cache_ttl,
                aave_v3_usd_net_supplies_cache_ttl,
                data_sources.clone(),
            );

            let tokens_resolver = TokensResolver::new(
                chain_type,
                chain_id,
                token_usd_price_and_total_supply_cache_ttl,
                data_sources.clone(),
            );

            let addresses_resolver =
                AddressesResolver::new(chain_type, chain_id, db.clone(), data_sources.clone());

            let erc4626_vaults_resolver = Erc4626VaultsResolver::new(
                chain_type,
                chain_id,
                erc4626_vaults_cache_ttl,
                data_sources.clone(),
            );

            let odyssey_resolver = OdysseyResolver::new(
                chain_type,
                chain_id,
                odyssey_strategy_assets_cache_ttl,
                data_sources.clone(),
            );

            let apr_data_resolver =
                AprDataResolver::new(chain_type, chain_id, odyssey_strategy_assets_cache_ttl);

            call_context.entry(chain_type).or_default().insert(
                chain_id,
                ChainCallContext {
                    chain_adapter_client: ChainAdapterClient::new(
                        chain_id,
                        chains.chain_adapter_url.clone(),
                        CHAIN_ADAPTER_TIMEOUT,
                    )
                    .unwrap_or_else(|err| {
                        panic!(
                            "Could not build chain adapter client for chain with id {chain_id}: {err:?}"
                        )
                    }),
                    resolvers: Resolvers {
                        prices: prices_resolver,
                        amm: amm_resolver,
                        liquity_v2: liquity_v2_resolver,
                        gmx_v1: gmx_v1_resolver,
                        aave_v3: aave_v3_resolver,
                        tokens: tokens_resolver,
                        addresses: addresses_resolver,
                        odyssey: odyssey_resolver,
                        apr_data: apr_data_resolver,
                        erc4626_vaults: erc4626_vaults_resolver,
                    },
                },
            );
        }
    }

    let coingecko_resolver =
        CoingeckoResolver::new(prices_cache_ttl, base_token_coingecko_ids, coingecko_client);
    let defillama_resolver =
        DefiLlamaResolver::new(prices_cache_ttl, defillama_client, defillama_chain_ids);

    let call_context = Arc::new(CallContext::new(
        coingecko_resolver,
        defillama_resolver,
        call_context,
    ));

    let global_filter = warp::any().map(move || call_context.clone());

    let v1_resolvers_filter = global_filter
        .and(warp::path("v1"))
        .and(warp::path("resolvers"));

    let tokens_resolver = v1_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("tokens"))
        .and(warp::query::<ResolveTokensQuery>())
        .and(warp::body::json())
        .and_then(routes::tokens::resolve);

    let prices_resolver = v1_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("prices"))
        .and(warp::body::json())
        .and_then(routes::prices::resolve);

    let v1_amm_resolvers_filter = v1_resolvers_filter.clone().and(warp::path("amms"));

    let amm_pools_resolver = v1_amm_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("pools"))
        .and(warp::query::<ResolveAmmPoolsQuery>())
        .and(warp::body::json())
        .and_then(routes::amms::pools::resolve);

    let amm_pool_tvls_resolver = v1_amm_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("tvls"))
        .and(warp::body::json())
        .and_then(routes::amms::tvls::resolve);

    let amm_pools_with_usd_tvls_resolver = v1_amm_resolvers_filter
        .clone()
        .and(warp::get())
        .and(warp::path!(
            "pools-with-usd-tvls" / ChainType / i32 / String
        ))
        .and_then(routes::amms::pools::get_all_with_usd_tvls);

    let amm_pools_liquidities_by_addresses_resolver = v1_amm_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("liquidities-by-addresses"))
        .and(warp::body::json())
        .and_then(routes::amms::pools::get_liquidities_by_addresses);

    let amm_pools_active_tick_and_liquidities_in_ranges_resolver = v1_amm_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("active-ticks-and-liquidities-in-ranges"))
        .and(warp::body::json())
        .and_then(routes::amms::pools::get_active_tick_and_liquidities_in_ranges);

    let amm_pools_active_ticks_resolver = v1_amm_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("active-ticks"))
        .and(warp::body::json())
        .and_then(routes::amms::pools::get_active_ticks);

    let amm_pools_ticks_in_range_resolver = v1_amm_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("ticks-in-ranges"))
        .and(warp::body::json())
        .and_then(routes::amms::pools::get_ticks_in_ranges);

    let v1_liquity_v2_resolvers_filter = v1_resolvers_filter.clone().and(warp::path("liquity-v2"));

    let liquity_v2_collaterals_resolver = v1_liquity_v2_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("collaterals"))
        .and(warp::body::json())
        .and_then(routes::liquity_v2::collaterals::resolve);

    let v1_gmx_v1_resolvers_filter = v1_resolvers_filter.clone().and(warp::path("gmx-v1"));

    let gmx_v1_collaterals_resolver = v1_gmx_v1_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("collaterals"))
        .and(warp::body::json())
        .and_then(routes::gmx_v1::collaterals::resolve);

    let v1_aave_v3_resolvers_filter = v1_resolvers_filter.clone().and(warp::path("aave-v3"));

    let aave_v3_collaterals_resolver = v1_aave_v3_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("collaterals"))
        .and(warp::body::json())
        .and_then(routes::aave_v3::collaterals::resolve);

    let aave_v3_usd_net_supplies_resolver = v1_aave_v3_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("usd-net-supplies"))
        .and(warp::body::json())
        .and_then(routes::aave_v3::usd_net_supplies::resolve);

    let latest_safe_blocks_resolver = v1_resolvers_filter
        .clone()
        .and(warp::get())
        .and(warp::path!("blocks" / ChainType / i32 / "latest-safe"))
        .and_then(routes::blocks::resolve_latest_safe);

    let blocks_at_timestamp_resolver = v1_resolvers_filter
        .clone()
        .and(warp::get())
        .and(warp::path!("blocks" / ChainType / i32 / i64))
        .and_then(routes::blocks::resolve_at);

    let address_classifications_resolver = v1_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("address-classifications"))
        .and(warp::body::json())
        .and_then(routes::address_classifications::resolve);

    let v1_erc4626_resolvers_filter =
        v1_resolvers_filter.clone().and(warp::path("erc4626-vaults"));

    let erc4626_brands_resolver = v1_erc4626_resolvers_filter
        .clone()
        .and(warp::get())
        .and(warp::path!(ChainType / i32 / "brands"))
        .and_then(routes::erc4626_vaults::resolve_brands);

    let erc4626_vaults_resolver_route = v1_erc4626_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("vaults"))
        .and(warp::body::json())
        .and_then(routes::erc4626_vaults::resolve_vaults);

    let erc4626_vault_resolver = v1_erc4626_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("vault"))
        .and(warp::body::json())
        .and_then(routes::erc4626_vaults::resolve_vault);

    let odyssey_strategy_assets_resolver = v1_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("odysseys" / "strategy-assets"))
        .and(warp::body::json())
        .and_then(routes::odyssey::strategy_assets::resolve);

    let apr_data_resolver = v1_resolvers_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("apr-datas"))
        .and(warp::body::json())
        .and_then(routes::apr_data::resolve);

    tracing::info!("Running server");

    warp::serve(
        tokens_resolver
            .or(prices_resolver)
            .or(amm_pools_resolver)
            .or(amm_pool_tvls_resolver)
            .or(amm_pools_with_usd_tvls_resolver)
            .or(amm_pools_liquidities_by_addresses_resolver)
            .or(amm_pools_active_tick_and_liquidities_in_ranges_resolver)
            .or(amm_pools_active_ticks_resolver)
            .or(amm_pools_ticks_in_range_resolver)
            .or(liquity_v2_collaterals_resolver)
            .or(gmx_v1_collaterals_resolver)
            .or(aave_v3_collaterals_resolver)
            .or(aave_v3_usd_net_supplies_resolver)
            .or(latest_safe_blocks_resolver)
            .or(blocks_at_timestamp_resolver)
            .or(address_classifications_resolver)
            .or(erc4626_brands_resolver)
            .or(erc4626_vaults_resolver_route)
            .or(erc4626_vault_resolver)
            .or(odyssey_strategy_assets_resolver)
            .or(apr_data_resolver)
            .recover(handle_rejection)
            .with(trace_route()),
    )
    .run((config.api.host, config.api.port))
    .await;
}
