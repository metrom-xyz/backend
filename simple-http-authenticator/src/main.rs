use std::net::IpAddr;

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
        warp::any()
            .map(move || token.clone())
            .and(warp::header::headers_cloned())
            .and_then(authorize),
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
                return Ok(StatusCode::UNAUTHORIZED);
            }
        },
        None => return Ok(StatusCode::UNAUTHORIZED),
    };

    if authorization != expected_authorization_header {
        Ok(StatusCode::UNAUTHORIZED)
    } else {
        Ok(StatusCode::NO_CONTENT)
    }
}
