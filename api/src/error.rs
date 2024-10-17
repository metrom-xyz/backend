use std::convert::Infallible;

use serde::Serialize;
use warp::{http::StatusCode, reject::Rejection, reply::Reply};

use crate::routes::v1;

#[derive(Serialize)]
pub struct ErrorResponse {
    pub code: u16,
    pub msg: String,
}

pub async fn handle_rejection(rejection: Rejection) -> Result<impl Reply, Infallible> {
    let code;

    let response: ErrorResponse = if rejection.is_not_found() {
        code = StatusCode::NOT_FOUND;
        ErrorResponse {
            code: code.as_u16(),
            msg: "Not found".into(),
        }
    } else if let Some(err) = rejection.find::<v1::error::ApiError>() {
        tracing::error!("An error occurred while processing a v1 API request: {err:?}");

        code = StatusCode::INTERNAL_SERVER_ERROR;
        ErrorResponse {
            code: code.as_u16(),
            msg: err.to_string(),
        }
    } else {
        tracing::error!("Unhandled rejection: {rejection:?}");
        code = StatusCode::INTERNAL_SERVER_ERROR;
        ErrorResponse {
            code: code.as_u16(),
            msg: "Unhandled internal server error".into(),
        }
    };

    Ok(warp::reply::with_status(warp::reply::json(&response), code))
}
