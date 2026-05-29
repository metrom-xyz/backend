use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use axum::{
    Json,
    extract::{Path, Query as AxumQuery, State},
};
use metrom_commons::{
    get_nested,
    http::ApiError,
    remove_nested,
    types::{
        ByChainTypeAndId, address::Address, chain_scoped_address::ChainScopedAddress,
        chain_type::ChainType, serde::SerdeU256,
    },
};
use metrom_resolver_client::PricedToken;
use reqwest_middleware::reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{db::assignments::LeaderboardRanks, types::call_context::CallContext};

#[derive(Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query)]
pub struct Query {
    /// An optional specific account for which to fetch distribution data of.
    pub account: Option<Address>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProcessedReceivedReward {
    /// The received reward address.
    pub address: ChainScopedAddress,
    #[schema(value_type = String, example = "10000000")]
    /// The received reward amount.
    pub amount: SerdeU256,
}

#[derive(Serialize, ToSchema)]
pub struct ProcessedTokensRank {
    /// The account.
    pub account: ChainScopedAddress,
    /// Its weight.
    pub weight: f64,
    /// Its position in the total leaderboard.
    pub position: i64,
    #[schema(value_type = String, example = "10000000")]
    /// The received points amount.
    pub distributed: Vec<ProcessedReceivedReward>,
}

#[derive(Serialize, ToSchema)]
pub struct ProcessedPointsRank {
    /// The account.
    pub account: ChainScopedAddress,
    /// Its weight.
    pub weight: f64,
    /// Its position in the total leaderboard.
    pub position: i64,
    #[schema(value_type = String, example = "10000000")]
    /// The received points amount.
    pub distributed: SerdeU256,
}

#[derive(Serialize, ToSchema)]
#[serde(tag = "type")]
#[serde(rename_all = "kebab-case")]
pub enum ProcessedLeaderboardRanks {
    #[serde(rename_all = "camelCase")]
    Points { ranks: Vec<ProcessedPointsRank> },
    #[serde(rename_all = "camelCase")]
    Tokens { ranks: Vec<ProcessedTokensRank> },
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    /// The resolved tokens
    pub resolved_priced_tokens: HashMap<ChainScopedAddress, PricedToken>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// When the leaderboard was last updated
    pub updated_at: Option<i32>,
    /// The leaderboard
    pub leaderboard: ProcessedLeaderboardRanks,
}

/// Gets a campaign tokens/points leaderboard.
///
/// Given a chain id and an campaign id, gets the top 5 accounts with the most
/// received tokens/points.
#[utoipa::path(
    get,
    operation_id = "get-leaderboards-v2",
    path = "/leaderboards/{chainType}/{chainId}/{campaignId}",
    tag = "Leaderboards",
    params(
        ("chainType" = ChainType, Path, description = "The type of the targeted chain."),
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("campaignId" = String, Path, description = "The id of the targeted campaign.", example = "0x0000000000000000000000000000000000000000000000000000000000000001"),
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
    State(call_context): State<Arc<CallContext>>,
    Path((chain_type, chain_id, campaign_id)): Path<(ChainType, i32, String)>,
    AxumQuery(query): AxumQuery<Query>,
) -> Result<Json<Response>, ApiError> {
    let leaderboard = call_context
        .db
        .get_leaderboard(chain_type, chain_id, campaign_id.clone(), query.account)
        .await
        .map_err(|cause| ApiError {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!(
                "Could not fetch leaderboard for campaign with id {campaign_id} in chain with type {chain_type} and id {chain_id} from the database"
            ),
            cause: Some(cause),
        })?;

    if leaderboard.ranks.is_empty() {
        return Ok(Json(Response {
            resolved_priced_tokens: HashMap::new(),
            updated_at: None,
            leaderboard: ProcessedLeaderboardRanks::Points { ranks: vec![] },
        }));
    }

    let (resolved_priced_tokens, processed_leaderboard) = match leaderboard.ranks {
        LeaderboardRanks::Tokens { ref ranks } => {
            let mut unpriced_selector: ByChainTypeAndId<HashSet<Address>> = HashMap::new();
            let mut priced_selector: ByChainTypeAndId<HashSet<Address>> = HashMap::new();

            for token_rank in ranks {
                for distro in &token_rank.distributed {
                    if distro.usd_price.is_none() {
                        priced_selector
                            .entry(chain_type)
                            .or_default()
                            .entry(chain_id)
                            .or_default()
                            .insert(distro.address);
                    } else {
                        unpriced_selector
                            .entry(chain_type)
                            .or_default()
                            .entry(chain_id)
                            .or_default()
                            .insert(distro.address);
                    }
                }
            }

            let (mut resolved_unpriced_tokens, mut resolved_priced_tokens) = futures::try_join!(
                call_context
                    .resolver
                    .resolve_unpriced_tokens(unpriced_selector),
                call_context.resolver.resolve_priced_tokens(priced_selector)
            )
            .map_err(|cause| ApiError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                message: "Could not resolve tokens".into(),
                cause: Some(cause.into()),
            })?;

            let unpriced_tokens = if resolved_unpriced_tokens.is_empty() {
                HashMap::new()
            } else {
                remove_nested!(resolved_unpriced_tokens, chain_type, chain_id).ok_or_else(
                    || ApiError {
                        status: StatusCode::INTERNAL_SERVER_ERROR,
                        message: format!(
                            "No resolved unpriced tokens in chain with type {chain_type} and id {chain_id}"
                        ),
                        cause: None,
                    },
                )?
            };

            let priced_tokens = if resolved_priced_tokens.is_empty() {
                HashMap::new()
            } else {
                remove_nested!(resolved_priced_tokens, chain_type, chain_id).ok_or_else(|| {
                    ApiError {
                        status: StatusCode::INTERNAL_SERVER_ERROR,
                        message: format!(
                            "No resolved priced tokens in chain with type {chain_type} and id {chain_id}"
                        ),
                        cause: None,
                    }
                })?
            };

            let mut resolved_priced_tokens: HashMap<ChainScopedAddress, PricedToken> =
                HashMap::new();
            let mut processed_ranks = vec![];
            for rank in ranks.iter() {
                let mut processed_distros = vec![];

                for distro in &rank.distributed {
                    let resolved = if let Some(usd_price) = distro.usd_price {
                        let token =
                            get_nested!(unpriced_tokens, distro.address).ok_or_else(|| ApiError {
                                status: StatusCode::INTERNAL_SERVER_ERROR,
                                message: format!(
                                    "Missing resolved unpriced token {}",
                                    distro.address
                                ),
                                cause: None,
                            })?;

                        PricedToken {
                            decimals: token.decimals,
                            name: token.name.clone(),
                            symbol: token.symbol.clone(),
                            usd_price,
                            extension: None,
                        }
                    } else {
                        get_nested!(priced_tokens, distro.address)
                            .ok_or_else(|| ApiError {
                                status: StatusCode::INTERNAL_SERVER_ERROR,
                                message: format!("Missing resolved priced token {}", distro.address),
                                cause: None,
                            })?
                            .clone()
                    };

                    let scoped_address = ChainScopedAddress::new(chain_type, distro.address);
                    resolved_priced_tokens.insert(scoped_address, resolved);
                    processed_distros.push(ProcessedReceivedReward {
                        address: scoped_address,
                        amount: distro.amount.into(),
                    });
                }

                processed_ranks.push(ProcessedTokensRank {
                    account: ChainScopedAddress::new(chain_type, rank.account),
                    position: rank.position,
                    weight: rank.weight,
                    distributed: processed_distros,
                });
            }

            (
                resolved_priced_tokens,
                ProcessedLeaderboardRanks::Tokens {
                    ranks: processed_ranks,
                },
            )
        }
        LeaderboardRanks::Points { ranks } => (
            HashMap::new(),
            ProcessedLeaderboardRanks::Points {
                ranks: ranks
                    .into_iter()
                    .map(|rank| ProcessedPointsRank {
                        account: ChainScopedAddress::new(chain_type, rank.account),
                        position: rank.position,
                        weight: rank.weight,
                        distributed: rank.distributed.into(),
                    })
                    .collect(),
            },
        ),
    };

    Ok(Json(Response {
        resolved_priced_tokens,
        updated_at: leaderboard
            .updated_at
            .map(|updated_at| updated_at.and_utc().timestamp() as i32),
        leaderboard: processed_leaderboard,
    }))
}
