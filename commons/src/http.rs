use std::net::SocketAddr;

use axum::{
    Json,
    extract::ConnectInfo,
    http::{Request, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use tower_http::{
    LatencyUnit,
    classify::{ServerErrorsAsFailures, SharedClassifier},
    trace::{
        DefaultOnBodyChunk, DefaultOnEos, DefaultOnFailure, DefaultOnRequest, DefaultOnResponse,
        TraceLayer,
    },
};
use tracing::{Level, Span};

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

type MakeSpanFn<B> = fn(&Request<B>) -> Span;

pub type RequestTraceLayer<B = axum::body::Body> = TraceLayer<
    SharedClassifier<ServerErrorsAsFailures>,
    MakeSpanFn<B>,
    DefaultOnRequest,
    DefaultOnResponse,
    DefaultOnBodyChunk,
    DefaultOnEos,
    DefaultOnFailure,
>;

fn make_request_span<B>(request: &Request<B>) -> Span {
    // The connection peer (set when the service is served with connect-info).
    // Behind a reverse proxy this is the proxy; `xff` carries the real client.
    let peer_ip = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(address)| address.ip().to_string())
        .unwrap_or_default();
    let xff = request
        .headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let ua = request
        .headers()
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    tracing::info_span!(
        "request",
        method = %request.method(),
        uri = %request.uri(),
        version = ?request.version(),
        peer_ip = %peer_ip,
        xff = %xff,
        ua = %ua,
    )
}

/// HTTP trace layer that emits an INFO log per request (method + path,
/// `X-Forwarded-For`, `User-Agent`) and per response (status + latency),
/// instead of the tower-http default which only surfaces failures at ERROR.
pub fn trace_layer<B>() -> RequestTraceLayer<B> {
    TraceLayer::new_for_http()
        .make_span_with(make_request_span as MakeSpanFn<B>)
        .on_request(DefaultOnRequest::new().level(Level::INFO))
        .on_response(
            DefaultOnResponse::new()
                .level(Level::INFO)
                .latency_unit(LatencyUnit::Millis),
        )
}
