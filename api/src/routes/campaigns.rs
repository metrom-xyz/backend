use std::sync::LazyLock;

use chrono::Utc;
use futures::{stream::FuturesUnordered, StreamExt, TryFutureExt};
use metrom_commons::{
    traits::Zero,
    types::{
        raw_specification::RawSpecification, Address, BigDecimal, BigUint, Bytes32, BD_0, BU_0,
    },
};
use serde::{Deserialize, Serialize};
use warp::{Rejection, Reply};

use crate::{
    error::{ApiError, GetCampaignsError},
    types::{CallContext, CampaignInfo, Token},
};

pub static BD_SECONDS_IN_YEAR: LazyLock<BigDecimal> =
    LazyLock::new(|| "31536000".parse::<BigDecimal>().unwrap());
pub static BD_100: LazyLock<BigDecimal> = LazyLock::new(|| "100".parse::<BigDecimal>().unwrap());

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GetCampaignsQuery {
    pub owner: Option<Address>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RewardWithUsdPriceAndRemaining {
    pub address: Address,
    pub decimals: BigUint,
    pub symbol: String,
    pub name: String,
    pub amount: BigUint,
    pub remaining: BigUint,
    pub usd_price: Option<BigDecimal>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PoolInfoWithAmm {
    pub amm: String,
    pub address: Address,
    pub token0: Token,
    pub token1: Token,
    pub fee: BigDecimal,
    pub tvl: Option<BigDecimal>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CampaignInfoWithApr {
    pub chain_id: BigUint,
    pub id: Bytes32,
    pub from: i64,
    pub to: i64,
    pub created_at: i64,
    pub snapshotted_at: Option<i64>,
    pub pool: PoolInfoWithAmm,
    pub specification: Option<RawSpecification>,
    pub rewards: Vec<RewardWithUsdPriceAndRemaining>,
    pub apr: Option<BigDecimal>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GetCampaignsResponse {
    pub campaigns: Vec<CampaignInfoWithApr>,
}

pub async fn get_campaigns(
    call_context: CallContext,
    query: GetCampaignsQuery,
) -> Result<impl Reply, Rejection> {
    let campaign_infos = if let Some(owner) = query.owner {
        let mut futures = call_context
            .metrom_subgraph_clients
            .iter()
            .map(|(chain_id, subgraph)| {
                subgraph.fetch_campaign_ids_by_owner(owner).map_ok(|ids| {
                    ids.into_iter()
                        .map(|id| (chain_id.clone(), id))
                        .collect::<Vec<(BigUint, Bytes32)>>()
                })
            })
            .collect::<FuturesUnordered<_>>();

        let mut filters = vec![];
        while let Some(res) = futures.next().await {
            let subfilters = res.map_err(|err| {
                warp::reject::custom(ApiError::GetCampaigns(GetCampaignsError::FetchByOwner(
                    owner, err,
                )))
            })?;
            filters.extend(subfilters.into_iter());
        }

        if filters.is_empty() {
            vec![]
        } else {
            call_context
                .db
                .get_campaign_infos(Some(filters), call_context.stale_measurements_limit)
                .await
                .map_err(|err| {
                    warp::reject::custom(ApiError::GetCampaigns(
                        GetCampaignsError::FetchCampaignInfosByAddress(owner, err),
                    ))
                })?
        }
    } else {
        call_context
            .db
            .get_campaign_infos(None, call_context.stale_measurements_limit)
            .await
            .map_err(|err| {
                warp::reject::custom(ApiError::GetCampaigns(
                    GetCampaignsError::FetchCampaignInfos(err),
                ))
            })?
    };

    let mut campaigns = vec![];
    for campaign_info in campaign_infos.into_iter() {
        let processed_campaign = process_raw_campaign(campaign_info);
        campaigns.push(processed_campaign);
    }

    Ok(warp::reply::json(&GetCampaignsResponse { campaigns }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetCampaignQuery {
    pub chain_id: BigUint,
    pub id: Bytes32,
}

pub async fn get_campaign(
    call_context: CallContext,
    query: GetCampaignQuery,
) -> Result<impl Reply, Rejection> {
    let campaign_info = call_context
        .db
        .get_campaign_info(
            &query.chain_id,
            &query.id,
            call_context.stale_measurements_limit,
        )
        .await
        .map_err(|err| {
            tracing::error!("Could not fetch info for campaign with id {} in chain id {} from the database: {:?}", query.id, query.chain_id, err);
            warp::reject::custom(ApiError::GetCampaign(query.id, query.chain_id, err))
        })?;

    let campaign = process_raw_campaign(campaign_info);

    Ok(warp::reply::json(&campaign))
}

pub fn process_raw_campaign(campaign_info: CampaignInfo) -> CampaignInfoWithApr {
    let now = Utc::now().naive_utc().and_utc().timestamp();
    let full_duration: BigUint = (campaign_info.to - campaign_info.from).into();
    let remaining_duration: BigUint = if now < campaign_info.from {
        (campaign_info.to - campaign_info.from).into()
    } else if campaign_info.from <= now && now < campaign_info.to {
        (campaign_info.to - now).into()
    } else {
        BU_0.clone()
    };

    let mut all_rewards_usd_value = Some(BD_0.clone());
    let mut remaining_rewards_usd_value = Some(BD_0.clone());
    let mut rewards_with_remaning = vec![];
    for reward in campaign_info.rewards.into_iter() {
        let remaining_amount =
            reward.amount.clone() * remaining_duration.clone() / full_duration.clone();

        let reward_amount: BigDecimal = reward.amount.clone().into();
        if let Some(usd_price) = reward.usd_price.clone() {
            if let Some(previous_all_rewards_usd_value) = all_rewards_usd_value {
                all_rewards_usd_value =
                    Some(previous_all_rewards_usd_value + (reward_amount * usd_price.clone()));
            } else {
                all_rewards_usd_value = None;
            }

            if let Some(previous_remaining_rewards_usd_value) = remaining_rewards_usd_value {
                let remaining_amount: BigDecimal = remaining_amount.clone().into();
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

    let (pool_tvl, remaining_rewards_tvl_ratio) = if let Some(pool_tvl) = campaign_info.pool.tvl {
        if let Some(remaining_rewards_usd_value) = remaining_rewards_usd_value {
            (
                Some(pool_tvl.clone()),
                Some(remaining_rewards_usd_value / pool_tvl),
            )
        } else {
            (Some(pool_tvl), None)
        }
    } else {
        (None, None)
    };

    let apr = if let Some(remaining_rewards_tvl_ratio) = remaining_rewards_tvl_ratio {
        if remaining_duration.is_zero() {
            None
        } else {
            let remaining_duration: BigDecimal = remaining_duration.into();
            let year_multiplier = BD_SECONDS_IN_YEAR.clone() / remaining_duration;
            let apr = remaining_rewards_tvl_ratio * year_multiplier * BD_100.clone();
            if !apr.is_zero() {
                Some(apr)
            } else {
                None
            }
        }
    } else {
        None
    };

    CampaignInfoWithApr {
        chain_id: campaign_info.chain_id,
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
        specification: campaign_info.specification,
        rewards: rewards_with_remaning,
        apr,
    }
}
