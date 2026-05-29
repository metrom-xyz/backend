pub mod coingecko;
pub mod covalent;
pub mod defillama;
pub mod dexscreener;

use std::time::Duration;

use reqwest_middleware::ClientBuilder;
use reqwest_retry::{RetryTransientMiddleware, policies::ExponentialBackoff};

use crate::constants::{
    RETRY_POLICY_MAX_RETRY_BOUND_SECONDS, RETRY_POLICY_MAX_TOTAL_DURATION_SECONDS,
    RETRY_POLICY_MIN_RETRY_BOUND_SECONDS,
};

pub type RetryableReqwestClient = reqwest_middleware::ClientWithMiddleware;

pub(crate) fn truncate_for_log(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let truncated: String = s.chars().take(max_chars).collect();
        format!("{truncated}…(truncated)")
    }
}

pub fn get_retryable_http_client(
    timeout: Duration,
) -> Result<RetryableReqwestClient, reqwest_middleware::reqwest::Error> {
    Ok(ClientBuilder::new(
        reqwest_middleware::reqwest::Client::builder()
            .timeout(timeout)
            .build()?,
    )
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
    .build())
}
