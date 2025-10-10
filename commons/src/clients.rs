pub mod coingecko;
pub mod defillama;

use std::time::Duration;

use reqwest_middleware::ClientBuilder;
use reqwest_retry::{RetryTransientMiddleware, policies::ExponentialBackoff};

use crate::constants::{
    RETRY_POLICY_MAX_RETRY_BOUND_SECONDS, RETRY_POLICY_MAX_TOTAL_DURATION_SECONDS,
    RETRY_POLICY_MIN_RETRY_BOUND_SECONDS,
};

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
