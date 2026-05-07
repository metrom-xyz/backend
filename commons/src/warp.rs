use std::convert::Infallible;

use serde::Serialize;
use warp::{
    http::StatusCode,
    reject::{Reject, Rejection},
    reply::Reply,
};

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub cause: anyhow::Error,
}

impl Reject for ApiError {}

#[cfg(feature = "http")]
impl From<crate::http::ApiError> for ApiError {
    fn from(value: crate::http::ApiError) -> Self {
        let cause = match value.cause {
            Some(cause) => cause.context(value.message),
            None => anyhow::Error::msg(value.message),
        };
        Self {
            status: value.status,
            cause,
        }
    }
}

/// Phase-2 shim: lets warp routes call resolvers that now return
/// `crate::http::ApiError`. Drop along with the rest of `commons::warp` once
/// every consumer has migrated.
#[cfg(feature = "http")]
pub fn rejection_from(err: crate::http::ApiError) -> Rejection {
    warp::reject::custom(ApiError::from(err))
}

#[macro_export]
macro_rules! api_error {
    ($status:expr, $($i:expr),*) => {
        Err(warp::reject::custom(metrom_commons::warp::ApiError {
            status: $status,
            cause: anyhow::anyhow!($($i),*)
        }))?;
    };
}

#[macro_export]
macro_rules! unwrap_or_api_error {
    ($res:expr, $status:expr, $($i:expr),*) => {
        anyhow::Context::with_context($res, || format!($($i),*))
            .map_err(|err| warp::reject::custom(metrom_commons::warp::ApiError {
                status: $status,
                cause: err
            }))?
    };
}

pub fn trace_route() -> warp::log::Log<impl Fn(warp::log::Info<'_>) + Clone> {
    warp::log::custom(move |info: warp::log::Info| {
        let referer = info.referer();

        // if the status is not found and we have no referer, do not log anything
        let status = info.status();
        if status.as_u16() == 404 {
            return;
        }

        let span = tracing::info_span!(
            "request",
            remote_addr = tracing::field::Empty,
            method = %info.method(),
            path = %info.path(),
            version = ?info.version(),
            referer = referer.map(display),
        );

        let _entered = span.enter();

        if status.is_success() {
            tracing::info!("Request successfully processed");
        } else {
            tracing::error!("Request processing failed with status {status}",);
        }
    })
}

pub trait ProcessingError {}

pub async fn handle_rejection(rejection: Rejection) -> Result<impl Reply, Infallible> {
    struct Error {
        pub status: StatusCode,
        pub message: String,
    }

    let error = if rejection.is_not_found() {
        Error {
            status: StatusCode::NOT_FOUND,
            message: "Not found".into(),
        }
    } else if let Some(error) = rejection.find::<ApiError>() {
        let mut message = vec![];
        for error in error.cause.chain() {
            message.push(format!("{error:?}"));
        }

        tracing::error!(
            "Request processing failed with known error: {}",
            message.join(" -> ")
        );

        Error {
            status: error.status,
            message: if error.status.is_server_error() {
                "Request processing failed".into()
            } else {
                error.cause.to_string()
            },
        }
    } else {
        tracing::error!("Request processing failed with unknown rejection: {rejection:?}");

        Error {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Request processing failed".into(),
        }
    };

    #[derive(Serialize)]
    struct Response {
        message: String,
    }

    Ok(warp::reply::with_status(
        warp::reply::json(&Response {
            message: error.message,
        }),
        error.status,
    ))
}
