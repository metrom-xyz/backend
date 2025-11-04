mod fungible_assets;

use std::{num::NonZeroU32, time::Duration};

use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use metrom_commons::clients::{RetryableReqwestClient, get_retryable_http_client};

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_RPS: u32 = 3;

pub struct BlockscoutApiClient {
    url: String,
    api_key: Option<String>,
    client: RetryableReqwestClient,
    rate_limiter: DefaultDirectRateLimiter,
}

impl BlockscoutApiClient {
    pub fn new(url: String, api_key: Option<String>) -> Result<Self, reqwest::Error> {
        Ok(Self {
            url: url.trim_end_matches("/").into(),
            api_key,
            client: get_retryable_http_client(TIMEOUT)?,
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::new(MAX_RPS).unwrap())),
        })
    }

    fn build_url(&self, endpoint_and_query: String) -> String {
        format!(
            "{}{}{}",
            self.url,
            endpoint_and_query,
            self.api_key
                .as_ref()
                .map(|api_key| format!("&apikey={api_key}"))
                .unwrap_or("".into())
        )
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_strip_end_slash_from_url() {
        let expected: String = "http://foo.bar".into();
        assert_eq!(
            BlockscoutApiClient::new("http://foo.bar/".into(), None)
                .unwrap()
                .url,
            expected
        )
    }
}
