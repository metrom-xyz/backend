use std::collections::HashSet;

use metrom_commons::{
    traits::{Pow, Zero},
    types::{Address, BigDecimal, BigUint, Bytes32},
};
use serde::{Deserialize, Serialize};
use warp::{http::StatusCode, Rejection, Reply};

use crate::{
    db::MetromDb,
    subgraph::OrderDirection,
    types::{CallContext, Token},
    unwrap_res_or_return_http_response,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetCampaignsQuery {
    pub page_size: usize,
    pub page_number: usize,
    pub order_direction: OrderDirection,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Reward {
    pub amount: BigUint,
    pub usd_value: Option<BigDecimal>,
    pub claimed: BigUint,
    pub recovered: BigUint,
    pub remaining: BigUint,
    pub token: Token,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PoolInfoWithChainId {
    pub address: Address,
    pub amm: String,
    pub token0: Token,
    pub token1: Token,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Campaign {
    pub id: Bytes32,
    pub created_at: i64,
    pub owner: Address,
    pub pending_owner: Address,
    pub from: i64,
    pub to: i64,
    pub pool: PoolInfoWithChainId,
    pub specification: Option<Bytes32>,
    pub root: Option<Bytes32>,
    pub data: Option<Bytes32>,
    pub rewards_usd_value: Option<BigDecimal>,
    pub apr: Option<BigDecimal>,
    pub rewards: Vec<Reward>,
    pub whitelist: Option<Vec<Address>>,
    pub blacklist: Option<Vec<Address>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    pub campaigns: Vec<Campaign>,
    pub amount: BigUint,
}

pub async fn get_campaigns(
    mut call_context: CallContext,
    query: GetCampaignsQuery,
) -> Result<Box<dyn Reply>, Rejection> {
    if query.page_size == 0 || query.page_size > 20 {
        return Ok(Box::new(warp::reply::with_status(
            warp::reply::reply(),
            warp::http::StatusCode::BAD_REQUEST,
        )));
    }

    let page_size = query.page_size;
    let page_size: i64 = unwrap_res_or_return_http_response!(
        query.page_size.try_into(),
        "Could not convert page size {page_size} to i64",
        StatusCode::INTERNAL_SERVER_ERROR
    );

    let page_number = query.page_number;
    let page_number: i64 = unwrap_res_or_return_http_response!(
        query.page_number.try_into(),
        "Could not convert page number {page_number} to i64",
        StatusCode::INTERNAL_SERVER_ERROR
    );

    let (campaigns_amount, mut db_campaigns) = unwrap_res_or_return_http_response!(
        call_context
            .db
            .get_paginated_sorted_campaigns_data(
                page_number,
                page_size,
                query.order_direction.clone()
            )
            .await,
        "Could not fetch campaigns data from the database",
        StatusCode::INTERNAL_SERVER_ERROR
    );

    let subgraph_campaigns = unwrap_res_or_return_http_response!(
        call_context
            .metrom_subgraph_client
            .fetch_sorted_campaigns(
                db_campaigns.keys().cloned().collect(),
                query.order_direction
            )
            .await,
        "Could not fetch campaigns data from the subgraph",
        StatusCode::INTERNAL_SERVER_ERROR
    );

    let unique_pools = subgraph_campaigns
        .iter()
        .map(|subgraph_campaign| subgraph_campaign.pool)
        .collect::<HashSet<Address>>();
    let pool_infos = unwrap_res_or_return_http_response!(
        call_context
            .pool_info_provider
            .fetch_unique_pools_info(unique_pools)
            .await,
        "Could not fetch unique pool infos",
        StatusCode::INTERNAL_SERVER_ERROR
    );

    let mut unique_reward_token_defillama_ids = HashSet::new();
    for subgraph_campaign in subgraph_campaigns.iter() {
        for subgraph_reward in subgraph_campaign.rewards.iter() {
            unique_reward_token_defillama_ids.insert(reward_token_address_to_defillama_id(
                subgraph_campaign.id.clone(),
                subgraph_reward.address,
                &call_context,
            ));
        }
    }
    let reward_token_prices = unwrap_res_or_return_http_response!(
        call_context
            .token_prices_provider
            .fetch_multiple_unique_token_prices(unique_reward_token_defillama_ids)
            .await,
        "Could not fetch unique reward token prices",
        StatusCode::INTERNAL_SERVER_ERROR
    );

    let mut campaigns = vec![];
    for subgraph_campaign in subgraph_campaigns.into_iter() {
        let mut rewards_usd_value = BigDecimal::zero();
        let mut rewards = vec![];
        for subgraph_reward in subgraph_campaign.rewards.into_iter() {
            let defillama_id = reward_token_address_to_defillama_id(
                subgraph_campaign.id.clone(),
                subgraph_reward.address,
                &call_context,
            );

            let usd_value = if let Some(token_price) = reward_token_prices.get(&defillama_id) {
                let reward_amount: BigDecimal = subgraph_reward.amount.clone().into();

                let humanized_reward_amount = reward_amount
                    / "10"
                        .parse::<BigDecimal>()
                        .unwrap()
                        .pow(subgraph_reward.decimals);

                let reward_amount_usd_value =
                    (humanized_reward_amount * token_price.clone()).with_scale(2);
                rewards_usd_value += reward_amount_usd_value.clone();
                Some(reward_amount_usd_value)
            } else {
                None
            };

            rewards.push(Reward {
                amount: subgraph_reward.amount,
                usd_value,
                claimed: subgraph_reward.claimed,
                recovered: subgraph_reward.recovered,
                remaining: subgraph_reward.remaining,
                token: Token {
                    address: subgraph_reward.address,
                    symbol: subgraph_reward.symbol,
                    name: subgraph_reward.name,
                    decimals: subgraph_reward.decimals,
                },
            });
        }

        let (whitelist, blacklist) = if let Some((whitelist, blacklist)) =
            db_campaigns.remove(&subgraph_campaign.id)
        {
            (
                whitelist.map(|whitelist| whitelist.list),
                blacklist.map(|blacklist| blacklist.list),
            )
        } else {
            tracing::error!(pool = %subgraph_campaign.pool, "Whitelist/blacklist info is unavailable");
            return Ok(Box::new(warp::reply::with_status(
                warp::reply::reply(),
                warp::http::StatusCode::INTERNAL_SERVER_ERROR,
            )));
        };

        if let Some(pool_info) = pool_infos.get(&subgraph_campaign.pool) {
            campaigns.push(Campaign {
                id: subgraph_campaign.id,
                created_at: subgraph_campaign.created_at.and_utc().timestamp(),
                owner: subgraph_campaign.owner,
                pending_owner: subgraph_campaign.pending_owner,
                from: subgraph_campaign.from.and_utc().timestamp(),
                to: subgraph_campaign.to.and_utc().timestamp(),
                pool: PoolInfoWithChainId {
                    address: pool_info.address,
                    amm: pool_info.amm.clone(),
                    token0: pool_info.token0.clone(),
                    token1: pool_info.token1.clone(),
                },
                specification: resolve_bytes32(subgraph_campaign.specification),
                root: resolve_bytes32(subgraph_campaign.root),
                data: resolve_bytes32(subgraph_campaign.data),
                rewards_usd_value: if rewards_usd_value.is_zero() {
                    None
                } else {
                    Some(rewards_usd_value)
                },
                // TODO: calculate this
                apr: None,
                rewards,
                whitelist,
                blacklist,
            });
        } else {
            tracing::error!(pool = %subgraph_campaign.pool, "Pool info is unavailable");
            return Ok(Box::new(warp::reply::with_status(
                warp::reply::reply(),
                warp::http::StatusCode::INTERNAL_SERVER_ERROR,
            )));
        }
    }

    Ok(Box::new(warp::reply::json(&Response {
        campaigns,
        amount: campaigns_amount,
    })))
}

fn reward_token_address_to_defillama_id(
    campaign_id: Bytes32,
    token_address: Address,
    call_context: &CallContext,
) -> String {
    if let Some(defillama_id) = call_context.token_defillama_ids.get(&token_address) {
        defillama_id.clone()
    } else {
        tracing::warn!("Non-whitelisted reward token {} detected on campaign {} while handling campaigns call: USD values could be null",
        token_address,
        campaign_id
            );
        format!("{}:{}", call_context.chain.clone(), token_address)
    }
}

fn resolve_bytes32(value: Bytes32) -> Option<Bytes32> {
    if value.is_zero() {
        None
    } else {
        Some(value)
    }
}
