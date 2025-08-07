use std::sync::Arc;

use alloy::primitives::B256;
use metrom_commons::types::chain_type::ChainType;
use warp::{Rejection, Reply};

use crate::{routes::v2, types::CallContext};

/// Gets a campaign tokens/points leaderboard.
///
/// Given a chain id and an campaign id, gets the top 5 accounts with the most
/// received tokens/points.
#[utoipa::path(
    get,
    operation_id = "get-leaderboards-v1",
    path = "/leaderboards/{chainId}/{campaignId}",
    tag = "Leaderboards",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("campaignId" = String, Path, description = "The id of the targeted campaign.", example = "0x0000000000000000000000000000000000000000000000000000000000000001"),
        v2::leaderboards::Query
    ),
    responses(
        (
            status = 200,
            description = "The top 5 accounts that have received the most tokens/points, along with a breakdown for each token (if the campaign distributes tokens).",
            body = v2::leaderboards::Response
        )
    ),
)]
#[deprecated(
    note = "This endpoint will only work for EVM chains: use the v2 endpoint to explicitly specify the chain type."
)]
pub async fn get_leaderboards(
    call_context: Arc<CallContext>,
    chain_id: i32,
    campaign_id: B256,
    query: v2::leaderboards::Query,
) -> Result<impl Reply, Rejection> {
    v2::leaderboards::get_leaderboards(call_context, ChainType::Evm, chain_id, campaign_id, query)
        .await
}
