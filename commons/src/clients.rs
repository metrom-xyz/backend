pub mod blocks;
pub mod subgraph;

use std::time::Duration;

use alloy::{
    providers::{
        fillers::{ChainIdFiller, FillProvider, JoinFill},
        Identity, ProviderBuilder, RootProvider,
    },
    rpc::client::RpcClient,
    transports::layers::RetryBackoffLayer,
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

pub fn get_chain_http_provider(
    chain_id: i32,
    rpc_url: String,
) -> Result<MetromProvider, url::ParseError> {
    let rpc_url: reqwest::Url = rpc_url.parse()?;

    let client = RpcClient::builder()
        .layer(RetryBackoffLayer::new(5, 500, u64::MAX))
        .http(rpc_url);

    Ok(ProviderBuilder::new()
        .disable_recommended_fillers()
        .filler(ChainIdFiller::new(Some(chain_id as u64)))
        .on_client(client))
}
