use std::collections::HashSet;

use metrom_commons::{Address, BigUint, Bytes32};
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
pub struct Reward {
    pub amount: BigUint,
    pub claimed: BigUint,
    pub unclaimed: BigUint,
    pub token: Token,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Campaign {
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

    let subgraph_campaigns = match call_context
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

    let mut campaigns = vec![];
    for subgraph_campaign in subgraph_campaigns.into_iter() {
        let rewards = subgraph_campaign
            .rewards
            .into_iter()
            .map(|subgraph_reward| Reward {
                amount: subgraph_reward.amount,
                claimed: subgraph_reward.claimed,
                unclaimed: subgraph_reward.unclaimed,
                token: Token {
                    address: subgraph_reward.address,
                    symbol: subgraph_reward.symbol,
                    name: subgraph_reward.name,
                    decimals: subgraph_reward.decimals,
                },
            })
            .collect::<Vec<Reward>>();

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

    Ok(Box::new(warp::reply::json(&campaigns)))
}
