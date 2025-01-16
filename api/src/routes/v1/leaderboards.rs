use std::{collections::HashMap, sync::Arc};

use alloy::primitives::{Address, B256};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

use crate::{
    db::assignments::LeaderboardRanks as DbLeaderboardRanks,
    types::{CallContext, PricedToken, UtoipaAddress, UtoipaB256, UtoipaU256},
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
    pub amount: UtoipaU256,
}

#[derive(Serialize, ToSchema)]
pub struct TokensRank {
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
#[serde(tag = "type")]
#[serde(rename_all = "kebab-case")]
pub enum LeaderboardRanks {
    #[serde(rename_all = "camelCase")]
    Points { ranks: Vec<PointsRank> },
    #[serde(rename_all = "camelCase")]
    Tokens { ranks: Vec<TokensRank> },
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub resolved_priced_tokens: HashMap<UtoipaAddress, PricedToken>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<i32>,
    pub leaderboard: LeaderboardRanks,
}

/// Gets a campaign tokens/points leaderboard.
///
/// Given a chain id and an campaign id, gets the top 5 accounts with the most
/// received tokens/points.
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
        (
            status = 200,
            description = "The top 5 accounts that have received the most tokens/points, along with a breakdown for each token (if the campaign distributes tokens).",
            body = Response
        )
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

    if raw_leaderboard.ranks.is_empty() {
        return Ok(warp::reply::json(&Response {
            resolved_priced_tokens: HashMap::new(),
            updated_at: None,
            leaderboard: LeaderboardRanks::Points { ranks: vec![] },
        }));
    }

    let (resolved_priced_tokens, leaderboard) = match raw_leaderboard.ranks {
        DbLeaderboardRanks::Tokens(raw_ranks) => {
            let mut resolve_tokens_params = HashMap::new();
            resolve_tokens_params.insert(
                chain_id,
                raw_ranks
                    .iter()
                    .flat_map(|rank| rank.distributed.keys().copied().collect::<Vec<Address>>())
                    .collect(),
            );

            let resolved_priced_tokens = call_context
                .resolver
                .resolve_priced_tokens(resolve_tokens_params)
                .await
                .map_err(|err| {
                    ApiError::GetLeaderboard(
                        chain_id,
                        campaign_id,
                        GetLeaderboardError::Resolve(err),
                    )
                })?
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
                    if !resolved_priced_tokens.contains_key(&token_address) {
                        return Err(ApiError::GetLeaderboard(
                            chain_id,
                            campaign_id,
                            GetLeaderboardError::MissingResolvedToken(token_address),
                        ))?;
                    }

                    distributions.push(ReceivedReward {
                        address: token_address.into(),
                        amount: amount.into(),
                    });
                }

                ranks.push(TokensRank {
                    account: raw_rank.account.into(),
                    weight: raw_rank.weight,
                    position: raw_rank.position,
                    distributed: distributions,
                });
            }

            (
                resolved_priced_tokens
                    .into_iter()
                    .map(|(address, token)| {
                        (
                            UtoipaAddress(address),
                            PricedToken {
                                decimals: token.decimals,
                                symbol: token.symbol,
                                name: token.name,
                                usd_price: token.usd_price,
                            },
                        )
                    })
                    .collect(),
                LeaderboardRanks::Tokens { ranks },
            )
        }
        DbLeaderboardRanks::Points(raw_ranks) => (
            HashMap::new(),
            LeaderboardRanks::Points {
                ranks: raw_ranks
                    .into_iter()
                    .map(|raw_rank| PointsRank {
                        account: raw_rank.account.into(),
                        weight: raw_rank.weight,
                        position: raw_rank.position,
                        distributed: raw_rank.distributed.into(),
                    })
                    .collect(),
            },
        ),
    };

    Ok(warp::reply::json(&Response {
        resolved_priced_tokens,
        updated_at: raw_leaderboard
            .updated_at
            .map(|updated_at| updated_at.and_utc().timestamp() as i32),
        leaderboard,
    }))
}
