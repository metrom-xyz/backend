pub mod auth;
pub mod invites;

use std::sync::Arc;

use metrom_commons::types::address::Address;
use utoipa::OpenApi;
use warp::{Filter, filters::BoxedFilter};

use crate::{
    routes::v1::{auth::PostTokenRequestBody, invites::PostInviteRedemptionRequestBody},
    types::CallContext,
};

#[derive(OpenApi)]
#[openapi(paths(
    auth::get_nonce,
    auth::post_token,
    invites::get_invites,
    invites::post_invite,
    invites::post_invite_redemption
))]
pub struct ApiDoc;

pub fn get_routes(
    global_filter: BoxedFilter<(Arc<CallContext>,)>,
) -> impl Filter<Extract = impl warp::Reply, Error = warp::Rejection> + Clone {
    let get_nonce = global_filter
        .clone()
        .and(warp::get())
        .and(warp::path!("v1" / "nonce" / Address))
        .and_then(auth::get_nonce);

    let post_token = global_filter
        .clone()
        .and(warp::post())
        .and(warp::path!("v1" / "tokens"))
        .and(warp::body::json::<PostTokenRequestBody>())
        .and_then(auth::post_token);

    let get_invites = global_filter
        .clone()
        .and(warp::get())
        .and(warp::path!("v1" / "invites"))
        .and(warp::header::header("Authorization"))
        .and_then(invites::get_invites);

    let post_invite = global_filter
        .clone()
        .and(warp::post())
        .and(warp::path!("v1" / "invites"))
        .and(warp::header::header("Authorization"))
        .and_then(invites::post_invite);

    let post_invite_redemption = global_filter
        .clone()
        .and(warp::post())
        .and(warp::path!("v1" / "invites" / "redemptions"))
        .and(warp::header::header("Authorization"))
        .and(warp::body::json::<PostInviteRedemptionRequestBody>())
        .and_then(invites::post_invite_redemption);

    get_nonce
        .or(post_token)
        .or(get_invites)
        .or(post_invite)
        .or(post_invite_redemption)
}
