pub mod blocks;
pub mod defillama;
pub mod subgraph;

use std::time::Duration;

use alloy::{
    providers::{
        fillers::{ChainIdFiller, FillProvider, JoinFill},
        Identity, ProviderBuilder, RootProvider,
    },
    rpc::client::RpcClient,
    transports::{
        layers::{RateLimitRetryPolicy, RetryBackoffLayer, RetryPolicy},
        TransportError,
    },
};
use reqwest_middleware::ClientBuilder;
use reqwest_retry::{policies::ExponentialBackoff, RetryTransientMiddleware};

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

pub type MetromProvider = FillProvider<JoinFill<Identity, ChainIdFiller>, RootProvider>;

#[derive(Debug, Default, Copy, Clone)]
pub struct ExtendedRetryPolicy(RateLimitRetryPolicy);

impl RetryPolicy for ExtendedRetryPolicy {
    fn should_retry(&self, error: &TransportError) -> bool {
        let should_retry = self.0.should_retry(error);
        if should_retry {
            should_retry
        } else if error.is_error_resp() {
            error.as_error_resp().unwrap().code == 520
        } else {
            false
        }
    }

    fn backoff_hint(&self, error: &TransportError) -> Option<std::time::Duration> {
        self.0.backoff_hint(error)
    }
}

pub fn get_chain_http_provider(
    chain_id: i32,
    rpc_url: String,
) -> Result<MetromProvider, url::ParseError> {
    let rpc_url: reqwest::Url = rpc_url.parse()?;

    let client = RpcClient::builder()
        .layer(RetryBackoffLayer::new_with_policy(
            5,
            500,
            u64::MAX,
            ExtendedRetryPolicy::default(),
        ))
        .http(rpc_url);

    Ok(ProviderBuilder::new()
        .disable_recommended_fillers()
        .filler(ChainIdFiller::new(Some(chain_id as u64)))
        .connect_client(client))
}
