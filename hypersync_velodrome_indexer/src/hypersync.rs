use std::{sync::Arc, time::Duration};

use anyhow::Context;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use hypersync_client::{
    Client, QueryResponse, SerializationFormat, net_types::Query, simple_types::Event,
};

#[derive(Clone)]
pub struct RateLimitedHyperSyncClient {
    inner: Client,
    rate_limiter: Arc<DefaultDirectRateLimiter>,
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
            inner,
            rate_limiter,
        })
    }

    pub async fn get_events(&self, query: Query) -> anyhow::Result<QueryResponse<Vec<Event>>> {
        self.rate_limiter.until_ready().await;
        self.inner.get_events(query).await
    }
}
