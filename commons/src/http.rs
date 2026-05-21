use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use tower_http::{
    LatencyUnit,
    classify::{ServerErrorsAsFailures, SharedClassifier},
    trace::{
        DefaultMakeSpan, DefaultOnBodyChunk, DefaultOnEos, DefaultOnFailure, DefaultOnRequest,
        DefaultOnResponse, TraceLayer,
    },
};
use tracing::Level;

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub message: String,
    pub cause: Option<anyhow::Error>,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let log_line = if let Some(cause) = &self.cause {
            let mut chained = vec![self.message.clone()];
            for error in cause.chain() {
                chained.push(format!("{error:?}"));
            }
            chained.join(" -> ")
        } else {
            self.message.clone()
        };

        // Server errors are real failures; client errors (404 etc.) are
        // expected outcomes — distinguish via log level so 404s don't look
        // like incidents.
        if self.status.is_server_error() {
            tracing::error!(status = %self.status, "Request processing failed: {log_line}");
        } else {
            tracing::warn!(status = %self.status, "Request rejected: {log_line}");
        }

        let message = if self.status.is_server_error() {
            "Request processing failed".into()
        } else {
            self.message
        };

        #[derive(Serialize)]
        struct Body {
            message: String,
        }

        (self.status, Json(Body { message })).into_response()
    }
}

pub type RequestTraceLayer = TraceLayer<
    SharedClassifier<ServerErrorsAsFailures>,
    DefaultMakeSpan,
    DefaultOnRequest,
    DefaultOnResponse,
    DefaultOnBodyChunk,
    DefaultOnEos,
    DefaultOnFailure,
>;

/// HTTP trace layer that emits an INFO log per request (method + path) and per
/// response (status + latency), instead of the tower-http default which only
/// surfaces failures at ERROR.
pub fn trace_layer() -> RequestTraceLayer {
    TraceLayer::new_for_http()
        .make_span_with(DefaultMakeSpan::new().level(Level::INFO))
        .on_request(DefaultOnRequest::new().level(Level::INFO))
        .on_response(
            DefaultOnResponse::new()
                .level(Level::INFO)
                .latency_unit(LatencyUnit::Millis),
        )
}
