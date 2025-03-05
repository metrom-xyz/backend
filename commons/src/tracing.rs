use thiserror::Error;
use tracing::subscriber::SetGlobalDefaultError;
use tracing_subscriber::{
    filter::{FromEnvError, LevelFilter},
    EnvFilter, FmtSubscriber,
};

#[derive(Error, Debug)]
pub enum SetupTracingError {
    #[error("Could not setup env filter")]
    EnvFilter(#[source] FromEnvError),
    #[error("Could not setup global subscriber")]
    GlobalSubscriber(#[source] SetGlobalDefaultError),
}

pub fn setup() -> Result<(), SetupTracingError> {
    let tracing_env_filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env()
        .map_err(SetupTracingError::EnvFilter)?;

    let subscriber = FmtSubscriber::builder()
        .json()
        .with_target(true)
        .with_span_list(true)
        .with_current_span(false)
        .with_env_filter(tracing_env_filter)
        .with_ansi(false)
        .finish();

    tracing::subscriber::set_global_default(subscriber).map_err(SetupTracingError::GlobalSubscriber)
}

pub mod warp {
    use std::convert::Infallible;

    use serde::Serialize;
    use warp::{
        filters::log::Info,
        http::StatusCode,
        reject::{Reject, Rejection},
        reply::Reply,
    };

    pub fn trace_route_success(name: &'static str) -> warp::log::Log<impl Fn(Info<'_>) + Clone> {
        use tracing::field::{display, Empty};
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

    pub async fn handle_rejection<E: Reject + std::error::Error>(
        rejection: Rejection,
    ) -> Result<impl Reply, Infallible> {
        let code;

        let response: ErrorResponse = if rejection.is_not_found() {
            code = StatusCode::NOT_FOUND;
            ErrorResponse {
                message: "Not found".into(),
            }
        } else {
            if let Some(error) = rejection.find::<E>() {
                let mut message = vec![error.to_string()];
                let mut source = error.source();
                while let Some(inner) = source {
                    message.push(format!("{inner:?}"));
                    source = inner.source();
                }

                tracing::error!(
                    "Request processing failed with known error: {}",
                    message.join(" \n caused by ")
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
}
