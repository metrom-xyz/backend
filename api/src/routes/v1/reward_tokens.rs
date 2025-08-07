use std::sync::Arc;

use metrom_commons::types::chain_type::ChainType;
use warp::{Rejection, Reply};

use crate::{routes::v2, types::CallContext};

/// Gets valid fee tokens.
///
/// Given a chain id, gets all the whitelisted reward tokens that can
/// be used in that chain in order to create a Metrom rewards based campaign,
/// including the minimum hourly rate that must be provided.
#[utoipa::path(
    get,
    operation_id = "get-reward-tokens-v1",
    path = "/reward-tokens/{chainId}",
    tag = "Fees",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
    ),
    responses(
        (status = 200, description = "A list of whitelisted reward tokens on the target chain.", body = v2::reward_tokens::Response)
    )
)]
#[deprecated(
    note = "This endpoint will only work for EVM chains: use the v2 endpoint to explicitly specify the chain type."
)]
pub async fn get_reward_tokens(
    call_context: Arc<CallContext>,
    chain_id: i32,
) -> Result<impl Reply, Rejection> {
    v2::reward_tokens::get_reward_tokens(call_context, ChainType::Evm, chain_id).await
}
