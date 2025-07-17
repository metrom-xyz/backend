use std::convert::Infallible;

use serde::Serialize;
use warp::{
    filters::log::Info,
    http::StatusCode,
    reject::{Reject, Rejection},
    reply::Reply,
};

#[derive(Debug)]
pub struct ApiError(pub anyhow::Error);

impl Reject for ApiError {}

#[macro_export]
macro_rules! api_error {
    ($($i:expr),*) => {
        warp::reject::custom(metrom_commons::warp::ApiError(anyhow::anyhow!($($i),*)));
    };
}

#[macro_export]
macro_rules! unwrap_or_api_error {
    ($res:expr, $($i:expr),*) => {
        anyhow::Context::with_context($res, || format!($($i),*))
            .map_err(|err| warp::reject::custom(metrom_commons::warp::ApiError(err)))?
    };
}

pub fn trace_route_success(name: &'static str) -> warp::log::Log<impl Fn(Info<'_>) + Clone> {
    use tracing::field::{Empty, display};
    warp::log::custom(move |info: warp::log::Info| {
        if !info.status().is_success() {
            return;
        }

        let span = tracing::info_span!(
            "request",
            route = name,
            remote_addr = Empty,
            method = %info.method(),
            path = %info.path(),
            version = ?info.version(),
            referer = Empty,
        );

        if let Some(remote_addr) = info.remote_addr() {
            span.record("remote_addr", display(remote_addr));
        }

        if let Some(referer) = info.referer() {
            span.record("referer", display(referer));
        }

        let _entered = span.enter();

        tracing::info!("Request successfully processed")
    })
}

pub trait ProcessingError {}

#[derive(Serialize)]
pub struct ErrorResponse {
    pub message: String,
}

pub async fn handle_rejection(rejection: Rejection) -> Result<impl Reply, Infallible> {
    let code;

    let response: ErrorResponse = if rejection.is_not_found() {
        code = StatusCode::NOT_FOUND;
        ErrorResponse {
            message: "Not found".into(),
        }
    } else {
        if let Some(error) = rejection.find::<ApiError>() {
            let mut message = vec![];
            for error in error.0.chain() {
                message.push(format!("{error:?}"));
            }

            tracing::error!(
                "Request processing failed with known error: {}",
                message.join(" -> ")
            );
        } else {
            tracing::error!("Request processing failed with unknown rejection: {rejection:?}");
        }

        code = StatusCode::INTERNAL_SERVER_ERROR;
        ErrorResponse {
            message: "Request processing failed".into(),
        }
    };

    Ok(warp::reply::with_status(warp::reply::json(&response), code))
}
