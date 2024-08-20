use std::{num::TryFromIntError, sync::LazyLock};

use ethers::{types::U256, utils::format_units};
use metrom_commons::{
    traits::{ToPrimitive, Zero},
    types::{Address, BigDecimal, BigUint, Bytes32, GenericRejection, Token, BD_0},
};
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::types::{CallContext, PoolInfoWithAmm, RewardWithUsdPrice};

const SECONDS_IN_YEAR: f64 = (60 * 60 * 24 * 365) as f64;
pub static BD_100: LazyLock<BigDecimal> = LazyLock::new(|| "100".parse::<BigDecimal>().unwrap());

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetCampaignsQuery {
    pub page_size: usize,
    pub page_number: usize,
    pub asc: Option<bool>,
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
    pub rewards: Vec<RewardWithUsdPrice>,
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
        let rewards_tvl_ratio = if let Some(pool_tvl) = campaign_info.pool.tvl.clone() {
            let mut rewards_usd_value = BD_0.clone();
            for reward in campaign_info.rewards.iter() {
                if let Some(usd_price) = &reward.usd_price {
                    let decimals = reward.decimals.clone().to_u32().ok_or_else(|| {
                        tracing::error!(
                            "Could not convert token decimals {} to u32",
                            reward.decimals,
                        );
                        warp::reject::custom(GenericRejection)
                    })?;
                    let amount: U256 = reward.amount.clone().into();
                    let amount = format_units(amount, decimals).map_err(|err| {
                        tracing::error!(
                            "Could not format token amount to human readable format: {:?}",
                            err
                        );
                        warp::reject::custom(GenericRejection)
                    })?;
                    let amount = amount.clone().parse::<BigDecimal>().map_err(|err| {
                        tracing::error!(
                            "Could not convert string {} to BigDecimal: {:?}",
                            amount,
                            err
                        );
                        warp::reject::custom(GenericRejection)
                    })?;
                    rewards_usd_value += amount * usd_price.clone();
                } else {
                    rewards_usd_value = BD_0.clone();
                    break;
                }
            }
            if rewards_usd_value.is_zero() {
                None
            } else {
                Some(rewards_usd_value / pool_tvl)
            }
        } else {
            None
        };

        let apr = if let Some(rewards_tvl_ratio) = rewards_tvl_ratio {
            let campaign_period = (campaign_info.to - campaign_info.from) as f64;
            let year_multiplier: BigDecimal = (SECONDS_IN_YEAR / campaign_period).into();
            (rewards_tvl_ratio * year_multiplier * BD_100.clone())
                .with_scale(2)
                .to_f64()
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
                tvl: campaign_info.pool.tvl,
            },
            whitelist: campaign_info.whitelist,
            blacklist: campaign_info.blacklist,
            rewards: campaign_info.rewards,
            apr,
        });
    }

    Ok(warp::reply::json(&Response {
        campaigns: campaign_infos_with_apr,
        amount: campaigns_amount,
    }))
}
