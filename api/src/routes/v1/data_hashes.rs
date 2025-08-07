use std::sync::Arc;

use alloy::primitives::B256;
use metrom_commons::types::chain_type::ChainType;
use warp::{Reply, reject::Rejection};

use crate::{routes::v2, types::CallContext};

/// Gets data hashes.
///
/// Given a chain and a campaign id, gets all the data hashes on Metrom in the
/// target chain, in the target time interval, for the target campaign.
#[utoipa::path(
    get,
    operation_id = "get-data-hashes-v1",
    path = "/data-hashes/{chainId}/{campaignId}",
    tag = "Data hashes",
    params(
        ("chainId" = i32, Path, description = "The id of the targeted chain."),
        ("campaignId" = String, Path, description = "The id of the targeted campaign.", example = "0x0000000000000000000000000000000000000000000000000000000000000001"),
        v2::data_hashes::Query
    ),
    responses(
        (
            status = 200,
            description = "A full list of data hashes for the targeted campaign on Metrom in the searched time interval.",
            body = v2::data_hashes::Response
        )
    ),
)]
#[deprecated(
    note = "This endpoint will only work for EVM chains: use the v2 endpoint to explicitly specify the chain type."
)]
pub async fn get_data_hashes(
    call_context: Arc<CallContext>,
    chain_id: i32,
    campaign_id: B256,
    query: v2::data_hashes::Query,
) -> Result<impl Reply, Rejection> {
    v2::data_hashes::get_data_hashes(call_context, ChainType::Evm, chain_id, campaign_id, query)
        .await
}
