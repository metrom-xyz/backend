mod db;
mod error;
mod routes;
mod subgraph;
mod types;

use std::{sync::Arc, time::Duration};

use alloy::primitives::B256;
use error::handle_rejection;
use metrom_resolver_client::ResolverClient;
use routes::campaigns::GetCampaignsQuery;
use subgraph::{amm::AmmSubgraphClient, metrom::MetromSubgraphClient};
use types::Config;
use warp::Filter;

use crate::{db::Db, types::CallContext};

const RESOLVER_TIMEOUT: Duration = Duration::from_secs(5);

pub async fn start() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Db::connect(config.db.connection_string, config.db.ca_certificate_path)
        .await
        .map(Arc::new)
        .expect("Could not get database connection pool");

    let mut metrom_subgraph_clients = vec![];
    let mut amm_subgraph_clients = vec![];
    for (chain_id, chain_config) in config.chains.into_iter() {
        metrom_subgraph_clients.push(
            MetromSubgraphClient::new(chain_id, chain_config.metrom_subgraph_url)
                .expect("Could not instantiate Metrom subgraph client"),
        );

        for (_, url) in chain_config.amm_subgraph_urls.into_iter() {
            amm_subgraph_clients.push(
                AmmSubgraphClient::new(chain_id, url)
                    .expect("Could not instantiate AMM subgraph client"),
            );
        }
    }
    let metrom_subgraph_clients = Arc::new(metrom_subgraph_clients);
    let amm_subgraph_clients = Arc::new(amm_subgraph_clients);

    let call_context = Arc::new(CallContext {
        db,
        metrom_subgraph_clients,
        amm_subgraph_clients,
        resolver: ResolverClient::new(config.resolver.endpoint, RESOLVER_TIMEOUT)
            .map(Arc::new)
            .expect("Could not instantiate resolver client"),
    });

    let global_filter = warp::any().map(move || call_context.clone());

    let v1_filter = global_filter.and(warp::get()).and(warp::path("v1"));

    let get_pools = v1_filter
        .clone()
        .and(warp::path!("pools"))
        .and(warp::any().map(move || config.pools_mininum_usd_tvl))
        .and(warp::query::<routes::pools::Query>())
        .and_then(routes::pools::get_pools);

    let get_campaigns = v1_filter
        .clone()
        .and(warp::path!("campaigns"))
        .and(warp::query::<GetCampaignsQuery>())
        .and_then(routes::campaigns::get_campaigns);

    let get_campaign = v1_filter
        .clone()
        .and(warp::path!("campaign" / i32 / B256))
        .and_then(routes::campaigns::get_campaign);

    let get_whitelisted_reward_tokens = v1_filter
        .clone()
        .and(warp::path!("whitelisted-reward-tokens"))
        .and(warp::query::<routes::whitelisted_reward_tokens::Query>())
        .and_then(routes::whitelisted_reward_tokens::get_whitelisted_reward_tokens);

    let get_activities = v1_filter
        .clone()
        .and(warp::path!("activities"))
        .and(warp::query::<routes::activities::Query>())
        .and_then(routes::activities::get_activities);

    let get_claims = v1_filter
        .clone()
        .and(warp::path!("claims"))
        .and(warp::query::<routes::claims::GetClaimsQuery>())
        .and_then(routes::claims::get_claims);

    let get_reimbursements = v1_filter
        .clone()
        .and(warp::path!("reimbursements"))
        .and(warp::query::<routes::claims::GetReimbursementsQuery>())
        .and_then(routes::claims::get_reimbursements);

    let cors = warp::cors()
        .allow_any_origin()
        .allow_method(warp::http::Method::GET)
        .allow_header("Content-Type")
        .max_age(600);

    warp::serve(
        get_campaigns
            .or(get_campaign)
            .or(get_pools)
            .or(get_whitelisted_reward_tokens)
            .or(get_activities)
            .or(get_claims)
            .or(get_reimbursements)
            .recover(handle_rejection)
            .with(cors)
            .with(warp::trace::request()),
    )
    .run((config.api.host, config.api.port))
    .await;
}
