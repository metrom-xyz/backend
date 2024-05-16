use std::collections::HashSet;

use metrom_commons::{Address, BigDecimal, BigUint, Bytes32};
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::{
    subgraph::{CampaignsOrderBy, CampaignsOrderDirection},
    types::{CallContext, PoolInfo, Token},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetCampaignsQuery {
    pub page_size: usize,
    pub page_number: usize,
    pub order_by: CampaignsOrderBy,
    pub order_direction: CampaignsOrderDirection,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Reward {
    pub amount: BigUint,
    pub usd_value: Option<BigDecimal>,
    pub claimed: BigUint,
    pub unclaimed: BigUint,
    pub token: Token,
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
    pub pool: PoolInfo,
    pub specification: Bytes32,
    pub root: Bytes32,
    pub data: Bytes32,
    pub rewards: Vec<Reward>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    pub campaigns: Vec<Campaign>,
    pub amount: usize,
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

    let (campaigns_amount, subgraph_campaigns) = match call_context
        .metrom_subgraph_client
        .fetch_sorted_paginated_campaigns(
            query.page_number,
            query.page_size,
            query.order_by,
            query.order_direction,
        )
        .await
    {
        Ok(subgraph_campaigns) => subgraph_campaigns,
        Err(err) => {
            tracing::error!(error = ?err, "Could not fetch campaigns from the subgraph");
            return Ok(Box::new(warp::reply::with_status(
                warp::reply::reply(),
                warp::http::StatusCode::INTERNAL_SERVER_ERROR,
            )));
        }
    };

    let unique_pools = subgraph_campaigns
        .iter()
        .map(|subgraph_campaign| subgraph_campaign.pool)
        .collect::<HashSet<Address>>();
    let pool_infos = match call_context
        .pool_info_provider
        .fetch_unique_pools_info(unique_pools)
        .await
    {
        Ok(pool_infos) => pool_infos,
        Err(err) => {
            tracing::error!(error = ?err, "Could not fetch unique pool infos");
            return Ok(Box::new(warp::reply::with_status(
                warp::reply::reply(),
                warp::http::StatusCode::INTERNAL_SERVER_ERROR,
            )));
        }
    };

    let mut unique_reward_tokens = HashSet::new();
    for subgraph_campaign in subgraph_campaigns.iter() {
        for subgraph_reward in subgraph_campaign.rewards.iter() {
            unique_reward_tokens.insert(subgraph_reward.address);
        }
    }
    let reward_token_prices = match call_context
        .token_prices_provider
        .fetch_multiple_unique_token_prices(call_context.chain.name, unique_reward_tokens)
        .await
    {
        Ok(prices) => prices,
        Err(err) => {
            tracing::error!(error = ?err, "Could not fetch unique reward token prices");
            return Ok(Box::new(warp::reply::with_status(
                warp::reply::reply(),
                warp::http::StatusCode::INTERNAL_SERVER_ERROR,
            )));
        }
    };

    let mut campaigns = vec![];
    for subgraph_campaign in subgraph_campaigns.into_iter() {
        let mut rewards = vec![];
        for subgraph_reward in subgraph_campaign.rewards.into_iter() {
            let usd_value =
                if let Some(token_price) = reward_token_prices.get(&subgraph_reward.address) {
                    let reward_amount = subgraph_reward.amount.to_bigdecimal();
                    Some(reward_amount * token_price)
                } else {
                    None
                };

            rewards.push(Reward {
                amount: subgraph_reward.amount,
                usd_value,
                claimed: subgraph_reward.claimed,
                unclaimed: subgraph_reward.unclaimed,
                token: Token {
                    address: subgraph_reward.address,
                    symbol: subgraph_reward.symbol,
                    name: subgraph_reward.name,
                    decimals: subgraph_reward.decimals,
                },
            });
        }

        if let Some(pool_info) = pool_infos.get(&subgraph_campaign.pool) {
            campaigns.push(Campaign {
                id: subgraph_campaign.id,
                created_at: subgraph_campaign.created_at.timestamp(),
                owner: subgraph_campaign.owner,
                pending_owner: subgraph_campaign.pending_owner,
                from: subgraph_campaign.from.timestamp(),
                to: subgraph_campaign.to.timestamp(),
                pool: pool_info.clone(),
                specification: subgraph_campaign.specification,
                root: subgraph_campaign.root,
                data: subgraph_campaign.data,
                rewards,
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
