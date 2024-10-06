use std::time::Duration;

use alloy::{
    providers::RootProvider,
    rpc::client::RpcClient,
    transports::{
        http::ReqwestTransport,
        layers::{RetryBackoffLayer, RetryBackoffService},
    },
};
use reqwest_middleware::ClientBuilder;
use reqwest_retry::{policies::ExponentialBackoff, RetryTransientMiddleware};
use thiserror::Error;

pub mod defillama;
pub mod subgraph;

pub const RETRY_POLICY_MIN_RETRY_BOUND_SECONDS: Duration = Duration::from_secs(1);
pub const RETRY_POLICY_MAX_RETRY_BOUND_SECONDS: Duration = Duration::from_secs(2);
pub const RETRY_POLICY_MAX_TOTAL_DURATION_SECONDS: Duration = Duration::from_secs(10);

pub type RetryableReqwestClient = reqwest_middleware::ClientWithMiddleware;

pub fn get_retryable_http_client(
    timeout: Duration,
) -> Result<RetryableReqwestClient, reqwest::Error> {
    Ok(
        ClientBuilder::new(reqwest::Client::builder().timeout(timeout).build()?)
            .with(
                RetryTransientMiddleware::new_with_policy(
                    ExponentialBackoff::builder()
                        .retry_bounds(
                            RETRY_POLICY_MIN_RETRY_BOUND_SECONDS,
                            RETRY_POLICY_MAX_RETRY_BOUND_SECONDS,
                        )
                        .build_with_total_retry_duration(RETRY_POLICY_MAX_TOTAL_DURATION_SECONDS),
                )
                .with_retry_log_level(tracing::Level::TRACE),
            )
            .build(),
    )
}

pub type RetryableReqwestTransport = RetryBackoffService<ReqwestTransport>;
pub type RetryableReqwestProvider = RootProvider<RetryableReqwestTransport>;

#[derive(Error, Debug)]
pub enum GetRetryableRpcHttpClientError {
    #[error("Could not parse URL")]
    ParseUrl(#[source] url::ParseError),
    #[error("Could not build retryable HTTP client")]
    BuildClient(#[source] reqwest::Error),
}

pub fn get_retryable_http_rpc_client(
    rpc_url: String,
) -> Result<RpcClient<RetryableReqwestTransport>, GetRetryableRpcHttpClientError> {
    let rpc_url: reqwest::Url = rpc_url
        .parse()
        .map_err(GetRetryableRpcHttpClientError::ParseUrl)?;

    Ok(RpcClient::builder()
        .layer(RetryBackoffLayer::new(5, 500, u64::MAX))
        .http(rpc_url))
}
