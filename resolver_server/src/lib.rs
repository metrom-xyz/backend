mod db;
mod heartbeat;
mod resolvers;
mod routes;
mod types;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{get, post},
};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::{
    clients::{
        coingecko::CoingeckoClient, covalent::CovalentPricesClient, defillama::DefiLlamaClient,
        dexscreener::DexScreenerClient,
    },
    types::ByChainTypeAndId,
};
use metrom_data_sources::registry::DataSourcesRegistry;
use resolvers::{gmx_v1::GmxV1Resolver, liquity_v2::LiquityV2Resolver};

use crate::{
    db::Db,
    resolvers::{
        aave_v3::AaveV3Resolver, addresses::AddressesResolver, amms::AmmResolver,
        apr_data::AprDataResolver, coingecko::CoingeckoResolver, covalent::CovalentResolver,
        defillama::DefiLlamaResolver, dexscreener::DexScreenerResolver, erc4626::Erc4626Resolver,
        fungible_assets::FungibleAssetsResolver, metrom::MetromResolver, odyssey::OdysseyResolver,
        prices::PricesResolver, tokens::TokensResolver,
    },
    types::{CallContext, ChainCallContext, Config, Resolvers},
};

const MAX_BODY_SIZE_BYTES: usize = 1024 * 32;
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

    let prices_cache_ttl = Duration::from_secs(config.caching.pricing_cache_ttl);
    let tvl_cache_ttl = Duration::from_secs(config.caching.tvl_cache_ttl);
    let liquidity_cache_ttl = Duration::from_secs(config.caching.liquidity_cache_ttl);
    let liquity_v2_collaterals_cache_ttl =
        Duration::from_secs(config.caching.liquity_v2_collaterals_cache_ttl);
    let gmx_v1_collaterals_cache_ttl =
        Duration::from_secs(config.caching.gmx_v1_collaterals_cache_ttl);
    let aave_v3_collaterals_cache_ttl =
        Duration::from_secs(config.caching.aave_v3_collaterals_cache_ttl);
    let aave_v3_usd_net_supplies_cache_ttl =
        Duration::from_secs(config.caching.aave_v3_usd_net_supplies_cache_ttl);
    let token_total_supply_cache_ttl =
        Duration::from_secs(config.caching.token_total_supply_cache_ttl);
    let tokens_cache_ttl = Duration::from_secs(config.caching.tokens_cache_ttl);
    let non_lp_negative_cache_ttl = Duration::from_secs(config.caching.non_lp_negative_cache_ttl);
    let token_protocols_cache_ttl = Duration::from_secs(config.caching.token_protocols_cache_ttl);
    let odyssey_strategy_assets_cache_ttl =
        Duration::from_secs(config.caching.odyssey_strategy_assets_cache_ttl);
    let erc4626_vaults_cache_ttl = Duration::from_secs(config.caching.erc4626_vaults_cache_ttl);
    let fungible_asset_support_cache_ttl =
        Duration::from_secs(config.caching.fungible_asset_support_cache_ttl);
    let eoa_classification_cache_ttl =
        Duration::from_secs(config.caching.eoa_classification_cache_ttl);
    let campaign_ids_by_owner_cache_ttl =
        Duration::from_secs(config.caching.campaign_ids_by_owner_cache_ttl);
    let whitelisted_tokens_cache_ttl =
        Duration::from_secs(config.caching.whitelisted_tokens_cache_ttl);
    let claim_accounts_cache_ttl = Duration::from_secs(config.caching.claim_accounts_cache_ttl);
    let activities_cache_ttl = Duration::from_secs(config.caching.activities_cache_ttl);
    let data_hashes_cache_ttl = Duration::from_secs(config.caching.data_hashes_cache_ttl);

    let coingecko_client = CoingeckoClient::new(config.coingecko_api_key)
        .expect("Could not instantiate Coingecko client");
    let defillama_client = DefiLlamaClient::new().expect("Could not instantiate DefiLlama client");
    let covalent_client = CovalentPricesClient::new(config.covalent_api_key)
        .expect("Could not instantiate Covalent prices client");
    let dexscreener_client =
        DexScreenerClient::new().expect("Could not instantiate DexScreener client");

    let mut base_token_coingecko_ids = HashSet::new();
    let mut defillama_chain_ids: ByChainTypeAndId<String> = HashMap::new();
    let mut coingecko_platform_ids: ByChainTypeAndId<String> = HashMap::new();
    let mut geckoterminal_network_ids: ByChainTypeAndId<String> = HashMap::new();
    let mut covalent_chain_slugs: ByChainTypeAndId<String> = HashMap::new();
    let mut dexscreener_chain_slugs: ByChainTypeAndId<String> = HashMap::new();
    for (chain_type, chains) in &config.chains {
        for (chain_id, chain_config) in &chains.configs {
            base_token_coingecko_ids.extend(chain_config.base_tokens.values().cloned());
            if let Some(id) = &chain_config.defillama_id {
                defillama_chain_ids
                    .entry(*chain_type)
                    .or_default()
                    .insert(*chain_id, id.clone());
            }
            if let Some(id) = &chain_config.coingecko_id {
                coingecko_platform_ids
                    .entry(*chain_type)
                    .or_default()
                    .insert(*chain_id, id.clone());
            }
            if let Some(id) = &chain_config.geckoterminal_id {
                geckoterminal_network_ids
                    .entry(*chain_type)
                    .or_default()
                    .insert(*chain_id, id.clone());
            }
            if let Some(id) = &chain_config.covalent_id {
                covalent_chain_slugs
                    .entry(*chain_type)
                    .or_default()
                    .insert(*chain_id, id.clone());
            }
            if let Some(id) = &chain_config.dexscreener_id {
                dexscreener_chain_slugs
                    .entry(*chain_type)
                    .or_default()
                    .insert(*chain_id, id.clone());
            }
        }
    }

    let coingecko_resolver = Arc::new(CoingeckoResolver::new(
        prices_cache_ttl,
        base_token_coingecko_ids,
        coingecko_platform_ids,
        geckoterminal_network_ids.clone(),
        coingecko_client,
    ));
    let defillama_resolver = Arc::new(DefiLlamaResolver::new(
        prices_cache_ttl,
        defillama_client,
        defillama_chain_ids,
    ));
    let covalent_resolver = Arc::new(CovalentResolver::new(
        prices_cache_ttl,
        covalent_client,
        covalent_chain_slugs,
    ));
    let dexscreener_resolver = Arc::new(DexScreenerResolver::new(
        prices_cache_ttl,
        dexscreener_chain_slugs,
        dexscreener_client,
    ));

    let mut heartbeat_urls: Vec<String> = vec![];
    let mut call_context: ByChainTypeAndId<ChainCallContext> = HashMap::new();
    for (chain_type, chains) in config.chains {
        for (chain_id, chain_config) in chains.configs {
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

            if let Some(source) = chain_config.data_sources.metrom {
                data_sources_builder
                    .with_metrom(chain_type, chain_id, source)
                    .await
                    .expect("Could not add metrom data source");
            }

            if let Some(sources) = chain_config.data_sources.multisigs {
                for source in sources {
                    data_sources_builder
                        .with_multisigs(chain_type, chain_id, source)
                        .await
                        .expect("Could not add multisigs data source");
                }
            }

            for (brand, source) in chain_config.data_sources.erc4626s {
                data_sources_builder
                    .with_erc4626(chain_type, chain_id, brand, source)
                    .expect("Could not add ERC-4626 vault data source");
            }

            for (brand, source) in chain_config.data_sources.odysseys {
                data_sources_builder
                    .with_odyssey(chain_type, chain_id, brand, source)
                    .expect("Could not add Odyssey data source");
            }

            let data_sources = Arc::new(data_sources_builder.build());

            heartbeat_urls.extend(data_sources.subgraph_heartbeat_urls().iter().cloned());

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
                coingecko_resolver.clone(),
                defillama_resolver.clone(),
                covalent_resolver.clone(),
                dexscreener_resolver.clone(),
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
                db.clone(),
                token_total_supply_cache_ttl,
                tokens_cache_ttl,
                non_lp_negative_cache_ttl,
                token_protocols_cache_ttl,
                chain_config.dex_aliases,
            );

            let addresses_resolver = AddressesResolver::new(
                chain_type,
                chain_id,
                db.clone(),
                data_sources.clone(),
                eoa_classification_cache_ttl,
            );

            let erc4626_resolver = Erc4626Resolver::new(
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

            let fungible_assets_resolver = data_sources
                .fungible_assets
                .get(&chain_type)
                .and_then(|by_id| by_id.get(&chain_id))
                .cloned()
                .map(|ds| FungibleAssetsResolver::new(ds, fungible_asset_support_cache_ttl));

            let metrom_resolver = data_sources
                .metrom
                .get(&chain_type)
                .and_then(|by_id| by_id.get(&chain_id))
                .and_then(|opt| opt.as_ref())
                .map(|_| {
                    MetromResolver::new(
                        chain_type,
                        chain_id,
                        data_sources.clone(),
                        campaign_ids_by_owner_cache_ttl,
                        whitelisted_tokens_cache_ttl,
                        claim_accounts_cache_ttl,
                        activities_cache_ttl,
                        data_hashes_cache_ttl,
                    )
                });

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
                        erc4626: erc4626_resolver,
                        fungible_assets: fungible_assets_resolver,
                        metrom: metrom_resolver,
                    },
                },
            );
        }
    }

    let call_context = Arc::new(CallContext::new(call_context));

    let amms_router = Router::new()
        .route("/pools", post(routes::amms::pools::resolve))
        .route("/tvls", post(routes::amms::tvls::resolve))
        .route(
            "/pools-with-usd-tvls/{chain_type}/{chain_id}/{dex}",
            get(routes::amms::pools::get_all_with_usd_tvls),
        )
        .route(
            "/liquidities-by-addresses",
            post(routes::amms::pools::get_liquidities_by_addresses),
        )
        .route(
            "/active-ticks-and-liquidities-in-ranges",
            post(routes::amms::pools::get_active_tick_and_liquidities_in_ranges),
        )
        .route("/active-ticks", post(routes::amms::pools::get_active_ticks))
        .route(
            "/ticks-in-ranges",
            post(routes::amms::pools::get_ticks_in_ranges),
        );

    let aave_v3_router = Router::new()
        .route("/collaterals", post(routes::aave_v3::collaterals::resolve))
        .route(
            "/usd-net-supplies",
            post(routes::aave_v3::usd_net_supplies::resolve),
        );

    let erc4626_router = Router::new()
        .route("/vaults", post(routes::erc4626::resolve))
        .route(
            "/vaults-with-usd-tvls/{chain_type}/{chain_id}/{brand}",
            get(routes::erc4626::get_all_with_usd_tvls),
        );

    let v1_resolvers_router = Router::new()
        .route("/tokens", post(routes::tokens::resolve))
        .route("/token-details", post(routes::token_details::resolve))
        .route("/prices", post(routes::prices::resolve))
        .nest("/amms", amms_router)
        .route(
            "/liquity-v2/collaterals",
            post(routes::liquity_v2::collaterals::resolve),
        )
        .route(
            "/gmx-v1/collaterals",
            post(routes::gmx_v1::collaterals::resolve),
        )
        .nest("/aave-v3", aave_v3_router)
        .route(
            "/blocks/{chain_type}/{chain_id}/latest-safe",
            get(routes::blocks::resolve_latest_safe),
        )
        .route(
            "/blocks/{chain_type}/{chain_id}/{timestamp}",
            get(routes::blocks::resolve_at),
        )
        .route(
            "/address-classifications",
            post(routes::address_classifications::resolve),
        )
        .nest("/erc4626", erc4626_router)
        .route(
            "/odysseys/strategy-assets",
            post(routes::odyssey::strategy_assets::resolve),
        )
        .route(
            "/fungible-assets/{chain_type}/{chain_id}/{address}",
            get(routes::fungible_assets::resolve),
        )
        .route("/apr-datas", post(routes::apr_data::resolve))
        .route(
            "/metrom/campaign-ids-by-owners",
            post(routes::metrom::resolve_campaign_ids_by_owners),
        )
        .route(
            "/metrom/{chain_type}/{chain_id}/whitelisted-fee-tokens",
            get(routes::metrom::resolve_whitelisted_fee_tokens),
        )
        .route(
            "/metrom/{chain_type}/{chain_id}/whitelisted-reward-tokens",
            get(routes::metrom::resolve_whitelisted_reward_tokens),
        )
        .route(
            "/metrom/{chain_type}/{chain_id}/claim-accounts",
            get(routes::metrom::resolve_claim_accounts),
        )
        .route(
            "/metrom/{chain_type}/{chain_id}/activities/{user}",
            get(routes::metrom::resolve_activities),
        )
        .route(
            "/metrom/{chain_type}/{chain_id}/data-hashes/{campaign_id}",
            get(routes::metrom::resolve_data_hashes_in_range),
        );

    let app = Router::new()
        .nest("/v1/resolvers", v1_resolvers_router)
        .layer(DefaultBodyLimit::max(MAX_BODY_SIZE_BYTES))
        .layer(metrom_commons::http::trace_layer())
        .with_state(call_context);

    let heartbeat_interval = Duration::from_secs(config.subgraphs_heartbeat_interval_seconds);
    tokio::spawn(heartbeat::run(heartbeat_urls, heartbeat_interval));

    tracing::info!("Running server");

    let listener = tokio::net::TcpListener::bind((config.api.host, config.api.port))
        .await
        .expect("Could not bind to address");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await
    .expect("Server crashed");
}
