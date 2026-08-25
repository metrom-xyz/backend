use std::{sync::Arc, time::Duration};

use anyhow::Context;
use backoff::{ExponentialBackoff, ExponentialBackoffBuilder};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use hypersync_client::{
    Client, QueryResponse, SerializationFormat, net_types::Query, simple_types::Event,
};
use metrom_commons::constants::{
    RETRY_POLICY_MAX_RETRY_BOUND_SECONDS, RETRY_POLICY_MAX_TOTAL_DURATION_SECONDS,
    RETRY_POLICY_MIN_RETRY_BOUND_SECONDS,
};

#[derive(Clone)]
pub struct RateLimitedHyperSyncClient {
    chain_id: i32,
    inner: Client,
    rate_limiter: Arc<DefaultDirectRateLimiter>,
    backoff: ExponentialBackoff,
}

impl RateLimitedHyperSyncClient {
    pub fn new(
        chain_id: i32,
        api_token: String,
        max_requests_per_minute: u32,
    ) -> anyhow::Result<Self> {
        let inner = Client::builder()
            .chain_id(chain_id as u64)
            .api_token(api_token)
            .serialization_format(SerializationFormat::CapnProto {
                should_cache_queries: false,
            })
            .build()
            .with_context(|| format!("Could not build HyperSync client for chain {chain_id}"))?;

        let period = Duration::from_secs(60) / max_requests_per_minute.max(1);
        let rate_limiter = Arc::new(RateLimiter::direct(
            Quota::with_period(period).expect("rate limiter period must be non-zero"),
        ));

        Ok(Self {
            chain_id,
            inner,
            rate_limiter,
            backoff: ExponentialBackoffBuilder::new()
                .with_initial_interval(RETRY_POLICY_MIN_RETRY_BOUND_SECONDS)
                .with_max_interval(RETRY_POLICY_MAX_RETRY_BOUND_SECONDS)
                .with_max_elapsed_time(Some(RETRY_POLICY_MAX_TOTAL_DURATION_SECONDS))
                .build(),
        })
    }

    pub async fn get_events(&self, query: Query) -> anyhow::Result<QueryResponse<Vec<Event>>> {
        backoff::future::retry_notify(
            self.backoff.clone(),
            || async {
                self.rate_limiter.until_ready().await;
                self.inner
                    .get_events(query.clone())
                    .await
                    .map_err(|err| backoff::Error::Transient {
                        err,
                        retry_after: None,
                    })
            },
            |err, delay: Duration| {
                tracing::warn!(
                    "Could not fetch events from HyperSync on chain {}, retrying in {delay:?}: {err:?}",
                    self.chain_id
                )
            },
        )
        .await
        .with_context(|| {
            format!(
                "Could not fetch events from HyperSync on chain {}",
                self.chain_id
            )
        })
    }
}
