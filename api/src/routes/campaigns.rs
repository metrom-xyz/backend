use std::{collections::HashSet, num::TryFromIntError};

use metrom_commons::{
    traits::{Pow, Zero},
    types::{Address, BigDecimal, BigUint, Bytes32, GenericRejection},
};
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::{
    db::MetromDb,
    subgraph::OrderDirection,
    types::{CallContext, Token},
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
) -> Result<impl Reply, Rejection> {
    // TODO: remove these test logs
    tracing::error!("Test error log");
    tracing::warn!("Test error log");

    if query.page_size == 0 || query.page_size > 20 {
        return Err(warp::reject::custom(GenericRejection));
    }

    let page_size: i64 = query.page_size.try_into().map_err(|err| {
        tracing::error!(
            "Could not convert page size {} to i64: {:?}",
            query.page_size,
            err
        );
        warp::reject::custom(GenericRejection)
    })?;

    let page_number: i64 = query
        .page_number
        .try_into()
        .map_err(|err: TryFromIntError| {
            tracing::error!(
                "Could not convert page number {} to i64: {:?}",
                query.page_number,
                err
            );
            warp::reject::custom(GenericRejection)
        })?;

    let (campaigns_amount, mut db_campaigns) = call_context
        .db
        .get_paginated_sorted_campaigns_data(
            (page_number - 1) * page_size,
            page_size,
            query.order_direction.clone(),
        )
        .await
        .map_err(|err| {
            tracing::error!("Could not fetch campaigns data from the database: {err:?}");
            warp::reject::custom(GenericRejection)
        })?;

    let subgraph_campaigns = call_context
        .metrom_subgraph_client
        .fetch_sorted_campaigns(
            db_campaigns.keys().cloned().collect(),
            query.order_direction,
        )
        .await
        .map_err(|err| {
            tracing::error!("Could not fetch campaigns data from the subgraph: {err:?}");
            warp::reject::custom(GenericRejection)
        })?;

    let unique_pools = subgraph_campaigns
        .iter()
        .map(|subgraph_campaign| subgraph_campaign.pool)
        .collect::<HashSet<Address>>();
    let pool_infos = call_context
        .pool_info_provider
        .fetch_unique_pools_info(unique_pools)
        .await
        .map_err(|err| {
            tracing::error!("Could not fetch unique pool infos: {err:?}");
            warp::reject::custom(GenericRejection)
        })?;

    let mut unique_reward_token_defillama_ids = HashSet::new();
    for subgraph_campaign in subgraph_campaigns.iter() {
        for subgraph_reward in subgraph_campaign.rewards.iter() {
            unique_reward_token_defillama_ids.insert(reward_token_address_to_defillama_id(
                subgraph_campaign.id,
                subgraph_reward.address,
                &call_context,
            ));
        }
    }
    let reward_token_prices = call_context
        .token_prices_provider
        .fetch_multiple_unique_token_prices(unique_reward_token_defillama_ids)
        .await
        .map_err(|err| {
            tracing::error!("Could not fetch unique reward token prices: {err:?}");
            warp::reject::custom(GenericRejection)
        })?;

    let mut campaigns = vec![];
    for subgraph_campaign in subgraph_campaigns.into_iter() {
        let mut rewards_usd_value = BigDecimal::zero();
        let mut rewards = vec![];
        for subgraph_reward in subgraph_campaign.rewards.into_iter() {
            let defillama_id = reward_token_address_to_defillama_id(
                subgraph_campaign.id,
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

        let (whitelist, blacklist) =
            if let Some((whitelist, blacklist)) = db_campaigns.remove(&subgraph_campaign.id) {
                (
                    whitelist.map(|whitelist| whitelist.list),
                    blacklist.map(|blacklist| blacklist.list),
                )
            } else {
                tracing::error!(
                    "Whitelist/blacklist info is unavailable for pool {}",
                    subgraph_campaign.pool
                );
                return Err(warp::reject::custom(GenericRejection));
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
            tracing::error!("Info for pool {} is unavailable", subgraph_campaign.pool);
            return Err(warp::reject::custom(GenericRejection));
        }
    }

    Ok(warp::reply::json(&Response {
        campaigns,
        amount: campaigns_amount,
    }))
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
