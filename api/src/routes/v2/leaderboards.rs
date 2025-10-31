use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::B256;
use metrom_commons::{
    api_error, remove_nested,
    types::{ByChainTypeAndId, address::Address, chain_type::ChainType},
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
pub struct Response {
    /// The resolved tokens
    pub resolved_priced_tokens: HashMap<Address, PricedToken>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// When the leaderboard was last updated
    pub updated_at: Option<i32>,
    /// The leaderboard
    pub leaderboard: LeaderboardRanks,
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
            leaderboard: LeaderboardRanks::Points { ranks: vec![] },
        }));
    }

    let resolved_priced_tokens = match leaderboard.ranks {
        LeaderboardRanks::Tokens { ref ranks } => {
            let mut selector: ByChainTypeAndId<HashSet<Address>> = HashMap::new();
            selector.entry(chain_type).or_default().insert(
                chain_id,
                // here we can unwrap as we checked for empty status earlier on
                ranks
                    .first()
                    .unwrap()
                    .distributed
                    .iter()
                    .map(|distro| distro.address)
                    .collect(),
            );

            let mut resolved_tokens = unwrap_or_api_error!(
                call_context
                    .resolver
                    .resolve_unpriced_tokens(selector)
                    .await,
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not resolve tokens"
            );
            let resolved_tokens = unwrap_or_api_error!(
                remove_nested!(resolved_tokens, chain_type, chain_id),
                StatusCode::INTERNAL_SERVER_ERROR,
                "No resolved tokens in chain with type {chain_type} and id {chain_id}"
            );

            let mut resolved_priced_tokens: HashMap<Address, PricedToken> = HashMap::new();
            for rank in ranks.iter() {
                for distro in rank.distributed.iter() {
                    if let Some(token) = resolved_tokens.get(&distro.address) {
                        resolved_priced_tokens.insert(
                            distro.address,
                            PricedToken {
                                decimals: token.decimals,
                                name: token.name.clone(),
                                symbol: token.symbol.clone(),
                                usd_price: distro.usd_price,
                            },
                        );
                    } else {
                        api_error!(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "Missing resolved token {}",
                            distro.address
                        );
                    }
                }
            }

            resolved_priced_tokens
        }
        _ => HashMap::new(),
    };

    Ok(warp::reply::json(&Response {
        resolved_priced_tokens,
        updated_at: leaderboard
            .updated_at
            .map(|updated_at| updated_at.and_utc().timestamp() as i32),
        leaderboard: leaderboard.ranks,
    }))
}
