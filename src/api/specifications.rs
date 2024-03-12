use std::convert::Infallible;

use serde_json::Value;
use warp::{body, http, path, post, reply, Filter, Rejection, Reply};

use crate::specification::Specification;

pub fn handlers() -> impl Filter<Extract = (impl Reply,), Error = Rejection> + Clone {
    let cors = warp::cors()
        .allow_any_origin()
        .allow_method(http::Method::POST)
        .allow_header("Content-Type")
        .max_age(600);

    let validate = path("specifications")
        .and(path("validations"))
        .and(post())
        .and(path::end())
        .and(body::json())
        .and_then(validate_specification)
        .with(cors);

    validate
}

/// Validates specifications.
///
/// Validates a campaign specification.
#[utoipa::path(
    post,
    path = "/specifications/validations",
    request_body = Specification,
    responses(
        (status = 204, description = "Validation was successful."),
        (status = 400, description = "Validation was unsuccessful.")
    )
)]
pub async fn validate_specification(raw_specification: Value) -> Result<impl Reply, Infallible> {
    match serde_json::from_value::<Specification>(raw_specification) {
        Ok(specification) => Ok(reply::with_status(
            reply::reply(),
            if specification.is_valid() {
                http::StatusCode::NO_CONTENT
            } else {
                http::StatusCode::BAD_REQUEST
            },
        )),
        Err(_) => Ok(reply::with_status(
            reply::reply(),
            http::StatusCode::BAD_REQUEST,
        )),
    }
}
