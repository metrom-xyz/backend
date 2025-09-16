mod db;
mod resolvers;
mod routes;
mod tx_manager;
pub mod types; // public to make tests work
mod utils;

use std::{collections::HashMap, sync::Arc};

use alloy::{
    network::{Ethereum, EthereumWallet, NetworkWallet},
    signers::local::PrivateKeySigner,
};
use metrom_commons::warp::{handle_rejection, trace_route_success};
use tokio::task::JoinSet;
use tracing::{Instrument, error_span};
use warp::Filter;

use crate::{
    resolvers::{blocks::BlocksResolver, tokens::TokensResolver},
    routes::{
        fees::FetchReimbursementFeesQuery,
        tokens::{FetchTokensMetadataQuery, FetchWhitelistedTokenRatesQuery},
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
    for (chain_id, chain_config) in config.chains.into_iter() {
        let rpc_provider = Arc::new(
            get_chain_http_provider(chain_id, chain_config.rpc.url).unwrap_or_else(|err| {
                panic!("Could not get chain HTTP provider for chain with id {chain_id}: {err:?})")
            }),
        );

        let metrom = Arc::new(Metrom::new(
            chain_config.metrom_address,
            rpc_provider.clone(),
        ));

        let updater_wallet = chain_config
            .transactions_manager
            .updater_private_key
            .parse::<PrivateKeySigner>()
            .map(EthereumWallet::new)
            .expect("Could not build updater signer");
        tracing::info!(
            "Submitting update transactions from address {}",
            NetworkWallet::<Ethereum>::default_signer_address(&updater_wallet)
        );

        let tx_manager = Arc::new(TransactionsManager::new(
            chain_id,
            db.clone(),
            updater_wallet,
            metrom.clone(),
            chain_config
                .transactions_manager
                .force_legacy
                .unwrap_or(false),
            chain_config
                .transactions_manager
                .max_campaign_updates_per_transaction,
            chain_config
                .transactions_manager
                .min_resubmission_time_seconds,
            chain_config.transactions_manager.min_confirmations,
        ));

        join_set.spawn(
            tx_manager
                .clone()
                .start_background_checker(chain_config.transactions_manager.refresh_schedule)
                .instrument(error_span!("background-checker", chain = chain_id)),
        );

        let multicall3 = Arc::new(Multicall3::new(
            chain_config.multicall3_address,
            rpc_provider.clone(),
        ));

        chain_context.insert(
            chain_id,
            ChainContext {
                chain_id,
                resolvers: Resolvers {
                    blocks: BlocksResolver::new(
                        chain_id,
                        rpc_provider,
                        chain_config.rpc.max_rps,
                        chain_config.safe_block_offset,
                        chain_config.rpc.max_batch_call_size,
                    ),
                    tokens: TokensResolver::new(chain_id, db.clone(), multicall3.clone()),
                },
                multicall3,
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
        .and_then(routes::blocks::fetch_latest_safe)
        .with(trace_route_success("$chainId/blocks/latest-safe"));

    let block_at_timestamp = v1_filter
        .clone()
        .and(warp::get())
        .and(warp::path!("blocks" / i64))
        .and_then(routes::blocks::fetch_at_timestamp)
        .with(trace_route_success("$chainId/blocks/$timestamp"));

    let tokens_metadata = v1_filter
        .clone()
        .and(warp::get())
        .and(warp::path!("tokens" / "metadata"))
        .and(warp::query::<FetchTokensMetadataQuery>())
        .and_then(routes::tokens::fetch_metadata)
        .with(trace_route_success("$chainId/tokens/metadata"));

    let whitelisted_token_rates = v1_filter
        .clone()
        .and(warp::get())
        .and(warp::path!("tokens" / "whitelisted" / "rates"))
        .and(warp::query::<FetchWhitelistedTokenRatesQuery>())
        .and_then(routes::tokens::fetch_whitelisted_token_rates)
        .with(trace_route_success("$chainId/tokens/whitelisted/rates"));

    let update_whitelisted_token_rates = v1_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("tokens" / "whitelisted" / "rates"))
        .and(warp::body::json())
        .and_then(routes::tokens::update_whitelisted_token_rates)
        .with(trace_route_success("$chainId/tokens/whitelisted/rates"));

    let resolved_reimbursement_fee = v1_filter
        .clone()
        .and(warp::get())
        .and(warp::path!("fees" / "reimbursement"))
        .and(warp::query::<FetchReimbursementFeesQuery>())
        .and_then(routes::fees::fetch_reimbursement_fees)
        .with(trace_route_success("$chainId/fees/reimbursement"));

    let distribute_rewards = v1_filter
        .clone()
        .and(warp::post())
        .and(warp::body::content_length_limit(MAX_BODY_SIZE_BYTES))
        .and(warp::path!("campaigns" / "distributions"))
        .and(warp::body::json())
        .and_then(routes::campaigns::distribute_rewards)
        .with(trace_route_success("$chainId/campaigns/distributions"));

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
                .or(whitelisted_token_rates)
                .or(update_whitelisted_token_rates)
                .or(resolved_reimbursement_fee)
                .or(distribute_rewards)
                .recover(handle_rejection)
                .with(cors),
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
