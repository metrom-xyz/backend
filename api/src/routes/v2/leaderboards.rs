use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::B256;
use metrom_commons::{
    get_nested, remove_nested,
    types::{ByChainTypeAndId, address::Address, chain_type::ChainType, serde::SerdeU256},
    unwrap_or_api_error,
};
use metrom_resolver_client::PricedToken;
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use warp::{Rejection, Reply};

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
    pub address: Address,
    #[schema(value_type = String, example = "10000000")]
    /// The received reward amount.
    pub amount: SerdeU256,
}

#[derive(Serialize, ToSchema)]
pub struct ProcessedTokensRank {
    /// The account.
    pub account: Address,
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
    pub account: Address,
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
    pub resolved_priced_tokens: HashMap<Address, PricedToken>,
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
    call_context: Arc<CallContext>,
    chain_type: ChainType,
    chain_id: i32,
    campaign_id: B256,
    query: Query,
) -> Result<impl Reply, Rejection> {
    let leaderboard = unwrap_or_api_error!(
        call_context
            .db
            .get_leaderboard(chain_type, chain_id, campaign_id, query.account,)
            .await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not fetch leaderboard for campaign with id {campaign_id} in chain with type {chain_type} and id {chain_id} from the database"
    );

    if leaderboard.ranks.is_empty() {
        return Ok(warp::reply::json(&Response {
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

            let (mut resolved_unpriced_tokens, mut resolved_priced_tokens) = unwrap_or_api_error!(
                futures::try_join!(
                    call_context
                        .resolver
                        .resolve_unpriced_tokens(unpriced_selector),
                    call_context.resolver.resolve_priced_tokens(priced_selector)
                ),
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not resolve tokens"
            );

            let unpriced_tokens = if resolved_unpriced_tokens.is_empty() {
                resolved_unpriced_tokens
            } else {
                unwrap_or_api_error!(
                    remove_nested!(resolved_unpriced_tokens, chain_type, chain_id),
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "No resolved unpriced tokens in chain with type {chain_type} and id {chain_id}"
                )
            };

            let priced_tokens = if resolved_priced_tokens.is_empty() {
                resolved_priced_tokens
            } else {
                unwrap_or_api_error!(
                    remove_nested!(resolved_priced_tokens, chain_type, chain_id),
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "No resolved priced tokens in chain with type {chain_type} and id {chain_id}"
                )
            };

            let mut resolved_priced_tokens: HashMap<Address, PricedToken> = HashMap::new();
            let mut processed_ranks = vec![];
            for rank in ranks.iter() {
                let mut processed_distros = vec![];

                for distro in &rank.distributed {
                    let resolved = if distro.usd_price.is_none() {
                        unwrap_or_api_error!(
                            get_nested!(priced_tokens, distro.address),
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "Missing resolved priced token {}",
                            distro.address
                        )
                        .clone()
                    } else {
                        let token = unwrap_or_api_error!(
                            get_nested!(unpriced_tokens, distro.address),
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "Missing resolved unpriced token {}",
                            distro.address
                        );

                        PricedToken {
                            decimals: token.decimals,
                            name: token.name.clone(),
                            symbol: token.symbol.clone(),
                            usd_price: distro.usd_price.unwrap(),
                        }
                    };

                    resolved_priced_tokens.insert(distro.address, resolved);
                    processed_distros.push(ProcessedReceivedReward {
                        address: distro.address,
                        amount: distro.amount.into(),
                    });
                }

                processed_ranks.push(ProcessedTokensRank {
                    account: rank.account,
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
                        account: rank.account,
                        position: rank.position,
                        weight: rank.weight,
                        distributed: rank.distributed.into(),
                    })
                    .collect(),
            },
        ),
    };

    Ok(warp::reply::json(&Response {
        resolved_priced_tokens,
        updated_at: leaderboard
            .updated_at
            .map(|updated_at| updated_at.and_utc().timestamp() as i32),
        leaderboard: processed_leaderboard,
    }))
}
