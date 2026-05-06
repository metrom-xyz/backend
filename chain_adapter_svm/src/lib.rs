#![allow(unexpected_cfgs)]

mod db;
mod resolvers;
mod routes;
mod tx_manager;
pub mod types; // public to make tests work

use std::{collections::HashMap, sync::Arc};

use anchor_client::{Client, Signer};
use anchor_lang::prelude::*;
use metrom_commons::warp::{handle_rejection, trace_route};
use solana_keypair::Keypair;
use tokio::task::JoinSet;
use warp::Filter;

use crate::{
    resolvers::{addresses::AddressesResolver, blocks::BlocksResolver, tokens::TokensResolver},
    routes::{
        addresses::FetchIsContractBatchQuery,
        tokens::{FetchTokensMetadataQuery, FetchWhitelistedTokenRatesQuery},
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

const MAX_BODY_SIZE_BYTES: u64 = 1024 * 32;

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

    let mut join_set = JoinSet::new();

    let mut chain_context = HashMap::new();
    for (chain_id, chain_config) in config.chains {
        let updater = Arc::new(Keypair::from_base58_string(
            &chain_config.transactions_manager.updater_private_key,
        ));
        tracing::info!(
            "Submitting update transactions from address {}",
            updater.pubkey()
        );

        let client = Client::new(chain_config.cluster, updater);
        let metrom = Arc::new(client.program(metrom::ID).unwrap());
        let rpc_client = Arc::new(metrom.rpc());

        let tx_manager = Arc::new(TransactionsManager::new(
            metrom.clone(),
            chain_config
                .transactions_manager
                .max_campaign_updates_per_transaction,
        ));

        chain_context.insert(
            chain_id,
            ChainContext {
                chain_id,
                resolvers: Resolvers {
                    blocks: BlocksResolver::new(
                        chain_id,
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

    let global_filter = warp::any().map(move || call_context.clone());

    let v1_filter = global_filter.and(warp::path("v1")).and(warp::path::param());

    let latest_safe_block = v1_filter
        .clone()
        .and(warp::get())
        .and(warp::path!("blocks" / "latest-safe"))
        .and_then(routes::blocks::fetch_latest_safe);

    let block_at_timestamp = v1_filter
        .clone()
        .and(warp::get())
        .and(warp::path!("blocks" / i64))
        .and_then(routes::blocks::fetch_at_timestamp);

    let tokens_metadata = v1_filter
        .clone()
        .and(warp::get())
        .and(warp::path!("tokens" / "metadata"))
        .and(warp::query::<FetchTokensMetadataQuery>())
        .and_then(routes::tokens::fetch_metadata);

    let is_contract_batch = v1_filter
        .clone()
        .and(warp::get())
        .and(warp::path!("addresses" / "is-contract"))
        .and(warp::query::<FetchIsContractBatchQuery>())
        .and_then(routes::addresses::fetch_is_contract_batch);

    let whitelisted_token_rates = v1_filter
        .clone()
        .and(warp::get())
        .and(warp::path!("tokens" / "whitelisted" / "rates"))
        .and(warp::query::<FetchWhitelistedTokenRatesQuery>())
        .and_then(routes::tokens::fetch_whitelisted_token_rates);

    let update_whitelisted_token_rates = v1_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("tokens" / "whitelisted" / "rates"))
        .and(warp::body::json())
        .and_then(routes::tokens::update_whitelisted_token_rates);

    let distribute_rewards = v1_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("campaigns" / "distributions"))
        .and(warp::body::json())
        .and_then(routes::campaigns::distribute_rewards);

    let cors = warp::cors()
        .allow_any_origin()
        .allow_method(warp::http::Method::GET)
        .allow_header("Content-Type")
        .max_age(600);

    join_set.spawn(
        warp::serve(
            latest_safe_block
                .or(block_at_timestamp)
                .or(tokens_metadata)
                .or(is_contract_batch)
                .or(whitelisted_token_rates)
                .or(update_whitelisted_token_rates)
                .or(distribute_rewards)
                .with(cors)
                .recover(handle_rejection)
                .with(trace_route()),
        )
        .run((config.host, config.port)),
    );

    if let Some(res) = join_set.join_next().await {
        match res {
            Ok(_) => panic!("A task stopped"),
            Err(err) => panic!("A task errored while joining: {err:?}"),
        };
    }
}
