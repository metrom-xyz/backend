use std::sync::Arc;

use metrom_chain_adapter_commons::DistributeRewardsBundle;
use metrom_commons::unwrap_or_api_error;
use warp::{reject::Rejection, reply::Reply};

use crate::types::context::CallContext;

pub async fn distribute_rewards(
    call_context: Arc<CallContext>,
    chain_id: i32,
    body: Vec<DistributeRewardsBundle>,
) -> Result<impl Reply, Rejection> {
    let chain_context = unwrap_or_api_error!(
        call_context.chain_context.get(&chain_id),
        "Unsupported chain with id {chain_id}"
    );

    unwrap_or_api_error!(
        chain_context.tx_manager.update_campaigns(body).await,
        "Could not broadcast the campaigns updates transaction on-chain"
    );

    Ok(warp::reply::reply())
}
