use std::net::IpAddr;

use metrom_commons::tracing::warp::{handle_rejection, trace_route_success};

use serde::Deserialize;
use warp::{
    http::{HeaderMap, StatusCode},
    reject::Rejection,
    reply::Reply,
    Filter,
};

#[derive(Debug, Deserialize)]
pub struct Config {
    pub host: IpAddr,
    pub port: u16,
    pub token: String,
}

#[tokio::main]
async fn main() {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let token = config.token;

    warp::serve(
        warp::get()
            .and(warp::path!("auth"))
            .and(warp::any().map(move || token.clone()))
            .and(warp::header::headers_cloned())
            .and_then(authorize)
            .with(trace_route_success("/v1/amm-pools/{chainId}/{dex}"))
            .recover(handle_rejection)
            .with(
                warp::cors()
                    .allow_any_origin()
                    .allow_method(warp::http::Method::GET)
                    .allow_header("Content-Type")
                    .max_age(600),
            ),
    )
    .run((config.host, config.port))
    .await;
}

async fn authorize(
    expected_authorization_header: String,
    mut headers: HeaderMap,
) -> Result<impl Reply, Rejection> {
    let authorization: String = match headers
        .remove("Authorization")
        .or(headers.remove("authorization"))
    {
        Some(value) => match value.to_str() {
            Ok(value) => value.into(),
            Err(err) => {
                tracing::error!("Could not convert Authorization header to string: {err:?}");
                return Ok(StatusCode::BAD_REQUEST);
            }
        },
        None => return Ok(StatusCode::BAD_REQUEST),
    };

    if authorization != expected_authorization_header {
        Ok(StatusCode::UNAUTHORIZED)
    } else {
        Ok(StatusCode::NO_CONTENT)
    }
}
