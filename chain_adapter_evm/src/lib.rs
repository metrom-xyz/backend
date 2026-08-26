mod db;
mod resolvers;
mod routes;
mod tx_manager;
pub mod types; // public to make tests work

use std::{collections::HashMap, sync::Arc, time::Duration};

use alloy::{
    network::{Ethereum, EthereumWallet, NetworkWallet},
    signers::local::PrivateKeySigner,
};
use axum::{
    Router,
    extract::DefaultBodyLimit,
    http::{Method, header},
    routing::{get, post},
};
use tokio::task::JoinSet;
use tower_http::{
    cors::{Any, CorsLayer},
    trace::TraceLayer,
};
use tracing::{Instrument, error_span};

use crate::{
    resolvers::{
        addresses::AddressesResolver, amm_pools::AmmPoolsResolver, blocks::BlocksResolver,
        tokens::TokensResolver,
    },
    tx_manager::TransactionsManager,
    types::{
        config::Config,
        context::{CallContext, ChainContext, Resolvers},
        contracts::{Metrom, Multicall3, get_chain_http_provider},
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

const MAX_BODY_SIZE_BYTES: usize = 1024 * 32;

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let concentrated_amm_pools_cache_ttl =
        Duration::from_secs(config.caching.concentrated_amm_pools_cache_ttl_seconds);

    let db = Arc::new(
        Db::connect(
            config.db.connection_string,
            config.db.pool_size,
            config.db.ca_certificate_path,
        )
        .await
        .expect("Could not connect to the database"),
    );

    let mut join_set = JoinSet::new();

    let mut chain_context = HashMap::new();
    for (chain_id, chain_config) in config.chains.into_iter() {
        let rpc_provider = Arc::new(
            get_chain_http_provider(chain_id, chain_config.rpc.urls, chain_config.rpc.max_rps)
                .unwrap_or_else(|err| {
                    panic!(
                        "Could not get chain HTTP provider for chain with id {chain_id}: {err:?})"
                    )
                }),
        );

        let metrom = Arc::new(Metrom::new(
            chain_config.metrom_address,
            rpc_provider.clone(),
        ));

        let tx_manager = if let Some(tx_manager_config) = chain_config.transactions_manager {
            let updater_wallet = tx_manager_config
                .updater_private_key
                .parse::<PrivateKeySigner>()
                .map(EthereumWallet::new)
                .expect("Could not build updater signer");
            tracing::info!(
                "Submitting update transactions from address {} on chain with id {chain_id}",
                NetworkWallet::<Ethereum>::default_signer_address(&updater_wallet)
            );

            let tx_manager = Arc::new(TransactionsManager::new(
                chain_id,
                db.clone(),
                updater_wallet,
                metrom.clone(),
                tx_manager_config.transaction_type,
                tx_manager_config.max_campaign_updates_per_transaction,
                tx_manager_config.min_resubmission_time_seconds,
                tx_manager_config.min_confirmations,
            ));

            join_set.spawn(
                tx_manager
                    .clone()
                    .start_background_checker(tx_manager_config.refresh_schedule)
                    .instrument(error_span!("background-checker", chain = chain_id)),
            );

            Some(tx_manager)
        } else {
            tracing::info!(
                "Chain with id {chain_id} configured as read-only — background transactions \
                checker will not be spawned and write routes will return 403"
            );
            if chain_config.transactions_manager.is_some() {
                tracing::warn!(
                    "Chain with id {chain_id} is read-only but has a `transactions_manager` \
                    config block — it will be ignored"
                );
            }
            None
        };

        let multicall3 = Arc::new(Multicall3::new(
            chain_config.multicall3_address,
            rpc_provider.clone(),
        ));

        let tokens = Arc::new(TokensResolver::new(
            chain_id,
            db.clone(),
            multicall3.clone(),
        ));

        chain_context.insert(
            chain_id,
            ChainContext {
                chain_id,
                resolvers: Resolvers {
                    amm_pools: AmmPoolsResolver::new(
                        chain_id,
                        db.clone(),
                        tokens.clone(),
                        multicall3.clone(),
                        concentrated_amm_pools_cache_ttl,
                    ),
                    blocks: BlocksResolver::new(
                        chain_id,
                        rpc_provider.clone(),
                        chain_config.safe_block_offset,
                        chain_config.rpc.max_batch_call_size,
                    ),
                    tokens,
                    addresses: AddressesResolver::new(
                        chain_id,
                        rpc_provider,
                        chain_config.rpc.max_batch_call_size,
                    ),
                },
                multicall3,
                metrom,
                tx_manager,
            },
        );
    }

    let call_context = Arc::new(CallContext { chain_context });

    let v1_router = Router::new()
        .route(
            "/blocks/latest-safe",
            get(routes::blocks::fetch_latest_safe),
        )
        .route(
            "/blocks/{timestamp}",
            get(routes::blocks::fetch_at_timestamp),
        )
        .route(
            "/amm-pools/concentrated",
            get(routes::amm_pools::fetch_concentrated),
        )
        .route("/tokens/metadata", get(routes::tokens::fetch_metadata))
        .route(
            "/tokens/circulating-supplies",
            get(routes::tokens::fetch_circulating_supplies),
        )
        .route(
            "/addresses/is-contract",
            get(routes::addresses::fetch_is_contract_batch),
        )
        .route(
            "/tokens/whitelisted/rates",
            get(routes::tokens::fetch_whitelisted_token_rates)
                .post(routes::tokens::update_whitelisted_token_rates),
        )
        .route(
            "/campaigns/distributions",
            post(routes::campaigns::distribute_rewards),
        );

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET])
        .allow_headers([header::CONTENT_TYPE])
        .max_age(Duration::from_secs(600));

    let app = Router::new()
        .nest("/v1/{chain_id}", v1_router)
        .layer(DefaultBodyLimit::max(MAX_BODY_SIZE_BYTES))
        .layer(TraceLayer::new_for_http())
        .layer(cors)
        .with_state(call_context);

    let host = config.host;
    let port = config.port;
    join_set.spawn(async move {
        let listener = tokio::net::TcpListener::bind((host, port))
            .await
            .expect("Could not bind to address");
        axum::serve(listener, app).await.expect("Server crashed");
    });

    if let Some(res) = join_set.join_next().await {
        match res {
            Ok(_) => panic!("A task stopped"),
            Err(err) => panic!("A task errored while joining: {err:?}"),
        };
    }
}
