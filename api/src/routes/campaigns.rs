use std::num::TryFromIntError;

use chrono::Utc;
use metrom_commons::{
    traits::ToPrimitive,
    types::{Address, BigUint, Bytes32, GenericRejection},
};
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::types::{CallContext, Token};

const SECONDS_IN_YEAR: f64 = (60 * 60 * 24 * 365) as f64;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetCampaignsQuery {
    pub page_size: usize,
    pub page_number: usize,
    pub asc: Option<bool>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RewardWithUsdPriceAndRemaining {
    pub address: Address,
    pub decimals: u32,
    pub symbol: String,
    pub name: String,
    pub amount: f64,
    pub remaining: f64,
    pub usd_price: Option<f64>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PoolInfoWithAmm {
    pub amm: String,
    pub address: Address,
    pub token0: Token,
    pub token1: Token,
    pub fee: f64,
    pub tvl: Option<f64>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CampaignInfoWithApr {
    pub id: Bytes32,
    pub from: i64,
    pub to: i64,
    pub created_at: i64,
    pub snapshotted_at: Option<i64>,
    pub pool: PoolInfoWithAmm,
    pub whitelist: Option<Vec<Address>>,
    pub blacklist: Option<Vec<Address>>,
    pub rewards: Vec<RewardWithUsdPriceAndRemaining>,
    pub apr: Option<f64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    pub campaigns: Vec<CampaignInfoWithApr>,
    pub amount: BigUint,
}

pub async fn get_campaigns(
    call_context: CallContext,
    query: GetCampaignsQuery,
) -> Result<impl Reply, Rejection> {
    if query.page_size == 0 || query.page_number < 1 || query.page_size > 20 {
        return Err(warp::reject::custom(GenericRejection));
    }

    let page_size: i32 = query.page_size.try_into().map_err(|err| {
        tracing::error!(
            "Could not convert page size {} to i32: {:?}",
            query.page_size,
            err
        );
        warp::reject::custom(GenericRejection)
    })?;

    let page_number: i32 = query
        .page_number
        .try_into()
        .map_err(|err: TryFromIntError| {
            tracing::error!(
                "Could not convert page number {} to i32: {:?}",
                query.page_number,
                err
            );
            warp::reject::custom(GenericRejection)
        })?;

    let (campaigns_amount, campaign_infos) = call_context
        .db
        .get_paginated_sorted_campaigns_data(
            call_context.stale_measurements_limit,
            (page_number - 1) * page_size,
            page_size,
            query.asc.unwrap_or(false),
        )
        .await
        .map_err(|err| {
            tracing::error!("Could not fetch campaigns data from the database: {err:?}");
            warp::reject::custom(GenericRejection)
        })?;

    let mut campaign_infos_with_apr = vec![];
    for campaign_info in campaign_infos.into_iter() {
        let now = Utc::now().naive_utc().and_utc().timestamp();
        let full_duration = (campaign_info.to - campaign_info.from) as f64;
        let remaining_duration = if now < campaign_info.from {
            campaign_info.to - campaign_info.from
        } else if campaign_info.from <= now && now < campaign_info.to {
            campaign_info.to - now
        } else {
            0
        } as f64;

        let mut all_rewards_usd_value = Some(0f64);
        let mut remaining_rewards_usd_value = Some(0f64);
        let mut rewards_with_remaning = vec![];
        for reward in campaign_info.rewards.into_iter() {
            let remaining_amount = reward.amount * remaining_duration / full_duration;

            if let Some(usd_price) = reward.usd_price {
                if let Some(previous_all_rewards_usd_value) = all_rewards_usd_value {
                    all_rewards_usd_value =
                        Some(previous_all_rewards_usd_value + (reward.amount * usd_price));
                } else {
                    all_rewards_usd_value = None;
                }

                if let Some(previous_remaining_rewards_usd_value) = remaining_rewards_usd_value {
                    remaining_rewards_usd_value =
                        Some(previous_remaining_rewards_usd_value + (remaining_amount * usd_price));
                } else {
                    remaining_rewards_usd_value = None;
                }
            }

            rewards_with_remaning.push(RewardWithUsdPriceAndRemaining {
                address: reward.address,
                decimals: reward.decimals,
                symbol: reward.symbol,
                name: reward.name,
                amount: reward.amount,
                remaining: remaining_amount,
                usd_price: reward.usd_price,
            });
        }

        let (pool_tvl, remaining_rewards_tvl_ratio) =
            if let Some(pool_tvl) = campaign_info.pool.tvl.clone() {
                let pool_tvl = pool_tvl.clone().to_f64().ok_or_else(|| {
                    tracing::error!("Could not convert USD pool TVL {pool_tvl} to f64");
                    warp::reject::custom(GenericRejection)
                })?;

                if let Some(remaining_rewards_usd_value) = remaining_rewards_usd_value {
                    (Some(pool_tvl), Some(remaining_rewards_usd_value / pool_tvl))
                } else {
                    (Some(pool_tvl), None)
                }
            } else {
                (None, None)
            };

        let apr = if let Some(remaining_rewards_tvl_ratio) = remaining_rewards_tvl_ratio {
            let campaign_period = (campaign_info.to - campaign_info.from) as f64;
            let year_multiplier = SECONDS_IN_YEAR / campaign_period;
            let apr = remaining_rewards_tvl_ratio * year_multiplier * 100f64;
            if apr > 0f64 {
                Some(apr)
            } else {
                None
            }
        } else {
            None
        };

        campaign_infos_with_apr.push(CampaignInfoWithApr {
            id: campaign_info.id,
            from: campaign_info.from,
            to: campaign_info.to,
            created_at: campaign_info.created_at,
            snapshotted_at: campaign_info.snapshotted_at,
            pool: PoolInfoWithAmm {
                address: campaign_info.pool.address,
                amm: campaign_info.pool.amm,
                token0: Token {
                    address: campaign_info.pool.token0.address,
                    symbol: campaign_info.pool.token0.symbol,
                    name: campaign_info.pool.token0.name,
                    decimals: campaign_info.pool.token0.decimals,
                },
                token1: Token {
                    address: campaign_info.pool.token1.address,
                    symbol: campaign_info.pool.token1.symbol,
                    name: campaign_info.pool.token1.name,
                    decimals: campaign_info.pool.token1.decimals,
                },
                fee: campaign_info.pool.fee,
                tvl: pool_tvl,
            },
            whitelist: campaign_info.whitelist,
            blacklist: campaign_info.blacklist,
            rewards: rewards_with_remaning,
            apr,
        });
    }

    Ok(warp::reply::json(&Response {
        campaigns: campaign_infos_with_apr,
        amount: campaigns_amount,
    }))
}
