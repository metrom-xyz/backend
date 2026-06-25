#![allow(unexpected_cfgs)]

mod db;
mod resolvers;
mod routes;
mod tx_manager;
pub mod types; // public to make tests work

use std::{collections::HashMap, sync::Arc, time::Duration};

use anchor_client::{Client, Signer};
use anchor_lang::prelude::*;
use axum::{
    Router,
    extract::DefaultBodyLimit,
    http::{Method, header},
    routing::{get, post},
};
use solana_keypair::Keypair;
use tower_http::cors::{Any, CorsLayer};

use crate::{
    resolvers::{
        addresses::AddressesResolver,
        blocks::{BlocksResolver, run_block_sampler},
        tokens::TokensResolver,
    },
    tx_manager::TransactionsManager,
    types::{
        config::Config,
        context::{CallContext, ChainContext, Resolvers},
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

declare_program!(metrom);

const MAX_BODY_SIZE_BYTES: usize = 1024 * 32;

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Arc::new(
        Db::connect(
            config.db.connection_string,
            config.db.pool_size,
            config.db.ca_certificate_path,
        )
        .await
        .expect("Could not connect to the database"),
    );

    let mut chain_context = HashMap::new();
    for (chain_id, chain_config) in config.chains {
        let updater = Arc::new(Keypair::from_base58_string(
            &chain_config.transactions_manager.updater_private_key,
        ));
        tracing::info!(
            "Submitting update transactions from address {}",
            updater.pubkey()
        );

        let client = Client::new(chain_config.cluster, updater.clone());
        let metrom = Arc::new(client.program(metrom::ID).unwrap());
        let rpc_client = Arc::new(metrom.rpc());

        let tx_manager = Arc::new(TransactionsManager::new(
            chain_id,
            db.clone(),
            metrom::ID,
            rpc_client.clone(),
            updater.clone(),
            chain_config
                .transactions_manager
                .max_campaign_updates_per_transaction,
            chain_config
                .transactions_manager
                .min_resubmission_time_seconds,
        ));

        let tx_manager_for_checker = tx_manager.clone();
        let refresh_schedule = chain_config.transactions_manager.refresh_schedule.clone();
        tokio::spawn(async move {
            tx_manager_for_checker
                .start_background_checker(refresh_schedule)
                .await;
        });

        tokio::spawn(run_block_sampler(
            chain_id,
            db.clone(),
            rpc_client.clone(),
            chain_config.max_rps,
            chain_config.safe_block_offset,
            Duration::from_secs(chain_config.block_sampler.sample_interval_seconds),
            Duration::from_secs(chain_config.block_sampler.retention_seconds),
        ));

        chain_context.insert(
            chain_id,
            ChainContext {
                chain_id,
                resolvers: Resolvers {
                    blocks: BlocksResolver::new(
                        chain_id,
                        db.clone(),
                        rpc_client.clone(),
                        chain_config.max_rps,
                        chain_config.safe_block_offset,
                    ),
                    tokens: TokensResolver::new(
                        chain_id,
                        db.clone(),
                        rpc_client.clone(),
                        chain_config.max_rps,
                    ),
                    addresses: AddressesResolver::new(
                        chain_id,
                        rpc_client.clone(),
                        chain_config.max_rps,
                    ),
                },
                rpc_client,
                metrom,
                tx_manager,
            },
        );
    }

    let call_context = Arc::new(CallContext { chain_context });

    let v1_router = Router::new()
        .route("/blocks/latest-safe", get(routes::blocks::fetch_latest_safe))
        .route(
            "/blocks/{timestamp}",
            get(routes::blocks::fetch_at_timestamp),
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
        .layer(metrom_commons::http::trace_layer())
        .layer(cors)
        .with_state(call_context);

    tracing::info!("Running server");

    let listener = tokio::net::TcpListener::bind((config.host, config.port))
        .await
        .expect("Could not bind to address");
    axum::serve(listener, app)
        .await
        .expect("Server crashed");
}
