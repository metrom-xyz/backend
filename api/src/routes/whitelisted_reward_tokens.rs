use metrom_commons::types::{Address, BigUint};
use serde::Serialize;
use warp::{http::StatusCode, Rejection, Reply};

use crate::{types::CallContext, unwrap_res_or_return_http_response};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WhitelistedRewardToken {
    pub address: Address,
    pub symbol: String,
    pub name: String,
    pub decimals: u32,
    pub minimum_rate: BigUint,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WhitelistedRewardTokens {
    pub tokens: Vec<WhitelistedRewardToken>,
}

// TODO: these tokens are fetched from the subgraph, but the API service also
// has configured whitelisted reward tokens in its config, so we could use
// this API to print out a warning in case stuff is not synced between the
// blockchain and here
pub async fn get_whitelisted_reward_tokens(
    call_context: CallContext,
) -> Result<Box<dyn Reply>, Rejection> {
    let whitelisted_tokens = unwrap_res_or_return_http_response!(
        call_context
            .metrom_subgraph_client
            .fetch_whitelisted_reward_tokens()
            .await,
        "Could not fetch whitelisted reward tokens",
        StatusCode::INTERNAL_SERVER_ERROR
    );

    Ok(Box::new(warp::reply::json(&WhitelistedRewardTokens {
        tokens: whitelisted_tokens
            .into_iter()
            .map(|whitelisted_token| WhitelistedRewardToken {
                address: whitelisted_token.token.address,
                symbol: whitelisted_token.token.symbol,
                name: whitelisted_token.token.name,
                decimals: whitelisted_token.token.decimals,
                minimum_rate: whitelisted_token.minimum_rate,
            })
            .collect::<Vec<WhitelistedRewardToken>>(),
    })))
}
