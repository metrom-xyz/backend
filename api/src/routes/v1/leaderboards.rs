use std::{collections::HashMap, sync::Arc};

use alloy::primitives::{Address, B256};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::{
    db::assignments::LeaderboardRanks as DbLeaderboardRanks,
    types::{CallContext, UtoipaAddress, UtoipaB256, UtoipaU256},
};

use super::error::{ApiError, GetLeaderboardError};

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct Query {
    /// An optional specific account for which to fetch distribution data of.
    pub account: Option<UtoipaAddress>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReceivedReward {
    pub address: UtoipaAddress,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub amount: UtoipaU256,
    pub usd_price: f64,
}

#[derive(Serialize, ToSchema)]
pub struct RewardsRank {
    pub account: UtoipaAddress,
    pub weight: f64,
    pub position: i64,
    pub distributed: Vec<ReceivedReward>,
}
#[derive(Serialize, ToSchema)]
pub struct PointsRank {
    pub account: UtoipaAddress,
    pub weight: f64,
    pub position: i64,
    pub distributed: UtoipaU256,
}

#[derive(Serialize, ToSchema)]
#[serde(untagged)]
pub enum LeaderboardRanks {
    #[serde(rename_all = "camelCase")]
    Points(Vec<PointsRank>),
    #[serde(rename_all = "camelCase")]
    Rewards(Vec<RewardsRank>),
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub updated_at: Option<i32>,
    pub ranks: LeaderboardRanks,
}

/// Gets a campaign rewards/points leaderboard.
///
/// Given a chain id and an campaign id, gets the top 5 accounts with the most
/// received rewards/points.
#[utoipa::path(
    get,
    path = "/leaderboards/{chainId}/{campaignId}",
    tag = "Leaderboards",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("campaignId" = UtoipaB256, Path, description = "The id of the targeted campaign."),
        Query
    ),
    responses(
        (status = 200, description = "The top 5 accounts that have received the most rewards, along with a breakdown for each reward.", body = Response)
    ),
)]
pub async fn get_leaderboards(
    call_context: Arc<CallContext>,
    chain_id: i32,
    campaign_id: B256,
    query: Query,
) -> Result<impl Reply, Rejection> {
    let raw_leaderboard = call_context
        .db
        .get_leaderboard(
            chain_id,
            campaign_id,
            query.account.map(|account| account.0),
        )
        .await
        .map_err(|err| {
            ApiError::GetLeaderboard(chain_id, campaign_id, GetLeaderboardError::ReadDb(err))
        })?;

    let ranks = match raw_leaderboard.ranks {
        DbLeaderboardRanks::Rewards(raw_ranks) => {
            if raw_ranks.is_empty() {
                return Ok(warp::reply::json(&Response {
                    updated_at: None,
                    ranks: LeaderboardRanks::Rewards(vec![]),
                }));
            }

            let mut resolve_reward_tokens_params = HashMap::new();
            resolve_reward_tokens_params.insert(
                chain_id,
                raw_ranks
                    .iter()
                    .flat_map(|rank| rank.distributed.keys().copied().collect::<Vec<Address>>())
                    .collect(),
            );

            tracing::info!(
                "Resolve leaderboard tokens params: {:?}",
                resolve_reward_tokens_params
            );

            let mut resolved_tokens = call_context
                .resolver
                .resolve_priced_tokens(resolve_reward_tokens_params)
                .await
                .map_err(|err| {
                    ApiError::GetLeaderboard(
                        chain_id,
                        campaign_id,
                        GetLeaderboardError::Resolve(err),
                    )
                })?;

            tracing::info!("Resolved leaderboard tokens: {:?}", resolved_tokens);

            let resolved_tokens =
                resolved_tokens
                    .remove(&chain_id)
                    .ok_or(ApiError::GetLeaderboard(
                        chain_id,
                        campaign_id,
                        GetLeaderboardError::MissingResolvedTokens,
                    ))?;

            let mut ranks = Vec::with_capacity(5);
            for raw_rank in raw_ranks.into_iter() {
                let mut distributions = Vec::with_capacity(5);
                for (token_address, amount) in raw_rank.distributed.into_iter() {
                    let resolved_token =
                        resolved_tokens
                            .get(&token_address)
                            .ok_or(ApiError::GetLeaderboard(
                                chain_id,
                                campaign_id,
                                GetLeaderboardError::MissingResolvedToken(token_address),
                            ))?;

                    distributions.push(ReceivedReward {
                        address: token_address.into(),
                        decimals: resolved_token.decimals,
                        symbol: resolved_token.symbol.clone(),
                        name: resolved_token.name.clone(),
                        amount: amount.into(),
                        usd_price: resolved_token.usd_price,
                    });
                }

                ranks.push(RewardsRank {
                    account: raw_rank.account.into(),
                    weight: raw_rank.weight,
                    position: raw_rank.position,
                    distributed: distributions,
                });
            }

            LeaderboardRanks::Rewards(ranks)
        }
        DbLeaderboardRanks::Points(raw_ranks) => {
            if raw_ranks.is_empty() {
                return Ok(warp::reply::json(&Response {
                    updated_at: None,
                    ranks: LeaderboardRanks::Rewards(vec![]),
                }));
            }

            LeaderboardRanks::Points(
                raw_ranks
                    .into_iter()
                    .map(|raw_rank| PointsRank {
                        account: raw_rank.account.into(),
                        weight: raw_rank.weight,
                        position: raw_rank.position,
                        distributed: raw_rank.distributed.into(),
                    })
                    .collect(),
            )
        }
    };

    Ok(warp::reply::json(&Response {
        updated_at: raw_leaderboard
            .updated_at
            .map(|updated_at| updated_at.and_utc().timestamp() as i32),
        ranks,
    }))
}
