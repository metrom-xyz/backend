use std::{collections::HashMap, sync::Arc};

use alloy::primitives::{Address, B256};
use serde::Serialize;
use utoipa::ToSchema;
use warp::{Rejection, Reply};

use crate::{
    db::assignments::LeaderboardItems as DbLeaderboardItems,
    types::{CallContext, UtoipaAddress, UtoipaB256, UtoipaU256},
};

use super::error::{ApiError, GetLeaderboardError};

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
pub struct RewardsReceiver {
    pub address: UtoipaAddress,
    pub received: Vec<ReceivedReward>,
}
#[derive(Serialize, ToSchema)]
pub struct PointsReceiver {
    pub address: UtoipaAddress,
    pub received: UtoipaU256,
}

#[derive(Serialize, ToSchema)]
#[serde(untagged)]
pub enum Leaderboard {
    #[serde(rename_all = "camelCase")]
    Points(Vec<PointsReceiver>),
    #[serde(rename_all = "camelCase")]
    Rewards(Vec<RewardsReceiver>),
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    pub updated_at: i32,
    pub leaderboard: Leaderboard,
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
        ("campaignId" = UtoipaB256, Path, description = "The id of the targeted campaign.")
    ),
    responses(
        (status = 200, description = "The top 5 accounts that have received the most rewards, along with a breakdown for each reward.", body = Vec<RewardsReceiver>)
    ),
)]
pub async fn get_leaderboards(
    call_context: Arc<CallContext>,
    chain_id: i32,
    campaign_id: B256,
) -> Result<impl Reply, Rejection> {
    let raw_leaderboard = call_context
        .db
        .get_leaderboard(chain_id, campaign_id)
        .await
        .map_err(|err| {
            ApiError::GetLeaderboard(chain_id, campaign_id, GetLeaderboardError::ReadDb(err))
        })?;

    let leaderboard = match raw_leaderboard.items {
        DbLeaderboardItems::Rewards(raw_receivers) => {
            let mut resolve_reward_tokens_params = HashMap::new();
            resolve_reward_tokens_params.insert(
                chain_id,
                raw_receivers
                    .iter()
                    .flat_map(|receiver| {
                        receiver
                            .received
                            .iter()
                            .copied()
                            .map(|(token_address, _)| token_address)
                            .collect::<Vec<Address>>()
                    })
                    .collect(),
            );

            let resolved_tokens = call_context
                .resolver
                .resolve_priced_tokens(resolve_reward_tokens_params)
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

            let mut receivers = Vec::with_capacity(5);
            for raw_receiver in raw_receivers.into_iter() {
                let mut receiveds = Vec::with_capacity(5);
                for (token_address, amount) in raw_receiver.received.into_iter() {
                    let resolved_token =
                        resolved_tokens
                            .get(&token_address)
                            .ok_or(ApiError::GetLeaderboard(
                                chain_id,
                                campaign_id,
                                GetLeaderboardError::MissingResolvedToken(token_address),
                            ))?;

                    receiveds.push(ReceivedReward {
                        address: token_address.into(),
                        decimals: resolved_token.decimals,
                        symbol: resolved_token.symbol.clone(),
                        name: resolved_token.name.clone(),
                        amount: amount.into(),
                        usd_price: resolved_token.usd_price,
                    });
                }

                receivers.push(RewardsReceiver {
                    address: raw_receiver.address.into(),
                    received: receiveds,
                });
            }

            Leaderboard::Rewards(receivers)
        }
        DbLeaderboardItems::Points(raw_receivers) => Leaderboard::Points(
            raw_receivers
                .into_iter()
                .map(|receiver| PointsReceiver {
                    address: receiver.address.into(),
                    received: receiver.received.into(),
                })
                .collect(),
        ),
    };

    Ok(warp::reply::json(&Response {
        updated_at: raw_leaderboard.updated_at.and_utc().timestamp() as i32,
        leaderboard,
    }))
}
