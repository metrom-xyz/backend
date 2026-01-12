use alloy::{
    providers::{
        Identity, ProviderBuilder, RootProvider,
        fillers::{ChainIdFiller, FillProvider, JoinFill},
    },
    rpc::client::RpcClient,
    transports::{
        TransportError,
        http::reqwest,
        layers::{RateLimitRetryPolicy, RetryBackoffLayer, RetryPolicy},
    },
};
use anyhow::Context;

pub type RpcProvider = FillProvider<JoinFill<Identity, ChainIdFiller>, RootProvider>;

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

pub fn get_chain_http_provider(chain_id: i32, rpc_url: String) -> anyhow::Result<RpcProvider> {
    let rpc_url = rpc_url
        .parse::<reqwest::Url>()
        .with_context(|| format!("Could not parse RPC URL {rpc_url}"))?;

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
