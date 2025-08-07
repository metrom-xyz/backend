use std::sync::Arc;

use metrom_commons::types::{address::Address, chain_type::ChainType};
use warp::{Reply, reject::Rejection};

use crate::{routes::v2, types::CallContext};

/// Gets user activities.
///
/// Given a chain id and an user address, gets all the user activities on Metrom in the
/// target chain, in the target time interval.
#[utoipa::path(
    get,
    operation_id = "get-activities-v1",
    path = "/activities/{chainId}/{user}",
    tag = "Activities",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("user" = String, Path, description = "The address of the targeted user."),
        v2::activities::Query
    ),
    responses(
        (
            status = 200,
            description = "A full list of activities the targeted user has performed on Metrom in the searched time interval.",
            body = v2::activities::Response
        )
    ),
)]
#[deprecated(
    note = "This endpoint will only work for EVM chains: use the v2 endpoint to explicitly specify the chain type."
)]
pub async fn get_activities(
    call_context: Arc<CallContext>,
    chain_id: i32,
    user: Address,
    query: v2::activities::Query,
) -> Result<impl Reply, Rejection> {
    v2::activities::get_activities(call_context, ChainType::Evm, chain_id, user, query).await
}
