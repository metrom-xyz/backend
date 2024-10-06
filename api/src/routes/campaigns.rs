use std::sync::LazyLock;

use alloy::primitives::{
    utils::{format_units, UnitsError},
    U256,
};
use chrono::Utc;
use futures::{stream::FuturesUnordered, StreamExt, TryFutureExt};
use metrom_commons::{
    traits::{ToPrimitive, Zero},
    types::{
        raw_specification::RawSpecification, Address, BigDecimal, BigUint, Bytes32,
        ParseBigDecimalError, U256FromBigUintError, BD_0, BU_0,
    },
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use warp::{Rejection, Reply};

use crate::{
    commons::SCALE_2,
    error::{ApiError, GetCampaignError, GetCampaignsError},
    types::{CallContext, CampaignInfo, CampaignStatus, Token},
};

pub static BD_SECONDS_IN_YEAR: LazyLock<BigDecimal> =
    LazyLock::new(|| "31536000".parse::<BigDecimal>().unwrap());
pub static BD_100: LazyLock<BigDecimal> = LazyLock::new(|| "100".parse::<BigDecimal>().unwrap());

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GetCampaignsQuery {
    pub status: Option<CampaignStatus>,
    pub owner: Option<Address>,
    pub chain_id: Option<BigUint>,
    pub amm: Option<String>,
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
            .filter(|(chain_id, _)| {
                if let Some(query_chain_id) = query.chain_id.clone() {
                    query_chain_id == **chain_id
                } else {
                    true
                }
            })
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
                .get_specific_campaign_infos(filters, call_context.stale_measurements_limit)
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
            .get_campaign_infos(
                query.chain_id,
                query.amm,
                query.status,
                call_context.stale_measurements_limit,
            )
            .await
            .map_err(|err| {
                warp::reject::custom(ApiError::GetCampaigns(
                    GetCampaignsError::FetchCampaignInfos(err),
                ))
            })?
    };

    let mut campaigns = vec![];
    for campaign_info in campaign_infos.into_iter() {
        let campaign_chain_id = campaign_info.chain_id.clone();
        let campaign_id = campaign_info.id;

        let processed_campaign = process_raw_campaign(campaign_info).map_err(|err| {
            tracing::error!(
                "Could not process raw campaign with id {} in chain id {} from the database: {:?}",
                campaign_id,
                campaign_chain_id.clone(),
                err
            );
            warp::reject::custom(ApiError::GetCampaigns(
                GetCampaignsError::ProcessRawCampaign(err),
            ))
        })?;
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
            warp::reject::custom(ApiError::GetCampaign(query.id, query.chain_id.clone(), GetCampaignError::FetchCampaignInfo(err)))
        })?;

    let campaign = process_raw_campaign(campaign_info).map_err(|err| {
        tracing::error!(
            "Could not process raw campaign with id {} in chain id {} from the database: {:?}",
            query.id,
            query.chain_id,
            err
        );
        warp::reject::custom(ApiError::GetCampaign(
            query.id,
            query.chain_id,
            GetCampaignError::ProcessRawCampaign(err),
        ))
    })?;

    Ok(warp::reply::json(&campaign))
}

#[derive(Error, Debug)]
pub enum ProcessRawCampaignError {
    #[error("Could not convert reward decimals {0} to u8")]
    ConvertRewardDecimals(BigUint),
    #[error("Could not convert reward amount from BigUint to U256")]
    ConvertRewardAmount(#[source] U256FromBigUintError),
    #[error("Could not humanize reward amount")]
    HumanizeRewardAmount(#[source] UnitsError),
    #[error("Could not parse humanized reward amount to BigDecimal")]
    ParseHumanizedRewardAmount(#[source] ParseBigDecimalError),
}

pub fn process_raw_campaign(
    campaign_info: CampaignInfo,
) -> Result<CampaignInfoWithApr, ProcessRawCampaignError> {
    let now = Utc::now().naive_utc().and_utc().timestamp();
    let full_duration: BigUint = (campaign_info.to - campaign_info.from).into();
    let remaining_duration: BigUint = if now < campaign_info.from {
        (campaign_info.to - campaign_info.from).into()
    } else if campaign_info.from <= now && now < campaign_info.to {
        (campaign_info.to - now).into()
    } else {
        BU_0.clone()
    };

    let mut rewards_usd_value = Some(BD_0.clone());
    let mut rewards_with_remaning = vec![];
    for reward in campaign_info.rewards.into_iter() {
        let remaining_amount =
            reward.amount.clone() * remaining_duration.clone() / full_duration.clone();

        if let Some(usd_price) = reward.usd_price.clone() {
            if let Some(previous_rewards_usd_value) = rewards_usd_value {
                let amount: U256 = reward
                    .amount
                    .clone()
                    .try_into()
                    .map_err(ProcessRawCampaignError::ConvertRewardAmount)?;
                let decimals = reward.decimals.0.to_u8().ok_or(
                    ProcessRawCampaignError::ConvertRewardDecimals(reward.decimals.clone()),
                )?;
                let humanized_amount: BigDecimal = format_units(amount, decimals)
                    .map_err(|err: UnitsError| ProcessRawCampaignError::HumanizeRewardAmount(err))?
                    .parse()
                    .map_err(ProcessRawCampaignError::ParseHumanizedRewardAmount)?;

                rewards_usd_value =
                    Some(previous_rewards_usd_value + (humanized_amount * usd_price));
            } else {
                rewards_usd_value = None;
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

    let rewards_tvl_ratio = if let Some(pool_tvl) = &campaign_info.pool.tvl {
        rewards_usd_value.map(|rewards_usd_value| rewards_usd_value / pool_tvl.clone())
    } else {
        None
    };

    let apr = if let Some(rewards_tvl_ratio) = rewards_tvl_ratio {
        if remaining_duration.is_zero() {
            None
        } else {
            let full_duration: BigDecimal = full_duration.into();
            let year_multiplier = BD_SECONDS_IN_YEAR.clone() / full_duration;
            let apr = rewards_tvl_ratio * year_multiplier * BD_100.clone();
            if !apr.is_zero() {
                Some(apr.with_scale(SCALE_2))
            } else {
                None
            }
        }
    } else {
        None
    };

    Ok(CampaignInfoWithApr {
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
            tvl: campaign_info.pool.tvl,
        },
        specification: campaign_info.specification,
        rewards: rewards_with_remaning,
        apr,
    })
}
