use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub message: String,
    pub cause: Option<anyhow::Error>,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if let Some(cause) = &self.cause {
            let mut chained = vec![self.message.clone()];
            for error in cause.chain() {
                chained.push(format!("{error:?}"));
            }
            tracing::error!(
                "Request processing failed: {}",
                chained.join(" -> ")
            );
        } else {
            tracing::error!("Request processing failed: {}", self.message);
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
