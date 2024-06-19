use std::time::Duration;

use reqwest_middleware::ClientBuilder;
use reqwest_retry::{policies::ExponentialBackoff, RetryTransientMiddleware};

pub mod defillama;
pub mod subgraph;

pub const RETRY_POLICY_MIN_RETRY_BOUND: Duration = Duration::from_secs(1);
pub const RETRY_POLICY_MAX_RETRY_BOUND: Duration = Duration::from_secs(2);
pub const RETRY_POLICY_MAX_TOTAL_DURATION: Duration = Duration::from_secs(5);

pub fn get_retryable_http_client(
    timeout: Duration,
) -> Result<reqwest_middleware::ClientWithMiddleware, reqwest::Error> {
    Ok(
        ClientBuilder::new(reqwest::Client::builder().timeout(timeout).build()?)
            .with(RetryTransientMiddleware::new_with_policy(
                ExponentialBackoff::builder()
                    .retry_bounds(RETRY_POLICY_MIN_RETRY_BOUND, RETRY_POLICY_MAX_RETRY_BOUND)
                    .build_with_total_retry_duration(RETRY_POLICY_MAX_TOTAL_DURATION),
            ))
            .build(),
    )
}
