use std::sync::Arc;

use alloy::{hex::ToHexExt, signers::Signature, transports::http::reqwest::StatusCode};
use metrom_commons::{
    api_error,
    types::{address::Address, serde::SerdeB256},
    unwrap_or_api_error,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use warp::{Rejection, Reply};

use crate::types::CallContext;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetNonceResponse {
    /// The nonce
    #[schema(value_type = String, example = "0x63D1471AC70377639C44B42093E290F3828A3C612CCD9C4170116ABD97DC7E74")]
    pub nonce: SerdeB256,
}

/// Gets nonce.
///
/// Gets a nonce for an account, which can then be signed by the account to request an auth token.
#[utoipa::path(
    get,
    operation_id = "get-nonce",
    path = "/nonces/{address}",
    tag = "Auth",
    responses(
        (
            status = 200,
            description = "Nonce data.",
            body = GetNonceResponse
        )
    )
)]
pub async fn get_nonce(
    call_context: Arc<CallContext>,
    address: Address,
) -> Result<impl Reply, Rejection> {
    let nonce = unwrap_or_api_error!(
        call_context.db.upsert_nonce(address).await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not upsert nonce"
    );

    Ok(warp::reply::json(&GetNonceResponse {
        nonce: nonce.into(),
    }))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PostTokenRequestBody {
    pub address: Address,
    #[schema(value_type = Object)]
    pub signature: Signature,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PostTokenResponse {
    /// The token
    pub token: String,
}

/// Creates an auth token.
///
/// Given a signed nonce, creates an auth token valid for the nonce signer.
#[utoipa::path(
    get,
    operation_id = "post-token",
    path = "/tokens",
    tag = "Auth",
    responses(
        (
            status = 200,
            description = "The auth token.",
            body = PostTokenResponse
        ),
        (
            status = 400,
            description = "The request is invalid (either no nonce for the user or invalid signature given).",
        ),
        (
            status = 403,
            description = "The given signature does not come from the given address.",
        )
    )
)]
pub async fn post_token(
    call_context: Arc<CallContext>,
    body: PostTokenRequestBody,
) -> Result<impl Reply, Rejection> {
    let PostTokenRequestBody { address, signature } = body;

    let nonce = unwrap_or_api_error!(
        call_context.db.get_nonce(address).await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Error while trying to fetch nonce for account {address}"
    );
    let nonce = unwrap_or_api_error!(
        nonce,
        StatusCode::BAD_REQUEST,
        "No nonce for account {address}"
    );

    let recovered_address: Address = unwrap_or_api_error!(
        signature.recover_address_from_msg(nonce.encode_hex_with_prefix()),
        StatusCode::BAD_REQUEST,
        "Could not extract signer from given signature for account {address}"
    )
    .into();

    if recovered_address != address {
        api_error!(StatusCode::FORBIDDEN, "Invalid signature");
    }

    let token = unwrap_or_api_error!(
        call_context.jwt.generate(address),
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not generate JWT for address {address}"
    );

    unwrap_or_api_error!(
        call_context.db.delete_nonce(address).await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not delete used nonce for address {address}"
    );

    Ok(warp::reply::json(&PostTokenResponse { token }))
}
