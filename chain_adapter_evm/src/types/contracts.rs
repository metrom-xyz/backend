use std::{
    future::Future,
    num::NonZeroU32,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context as TaskContext, Poll},
    time::Duration,
};

const RPC_HTTP_TIMEOUT: Duration = Duration::from_secs(5);

use alloy::{
    providers::{
        Identity, ProviderBuilder, RootProvider,
        fillers::{ChainIdFiller, FillProvider, JoinFill},
    },
    rpc::{
        client::RpcClient,
        json_rpc::{RequestPacket, ResponsePacket},
    },
    sol,
    transports::{
        TransportError,
        http::Http,
        layers::{RateLimitRetryPolicy, RetryBackoffLayer, RetryPolicy},
    },
};
use anyhow::{Context, anyhow};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use tower::Service;

sol! {
    #[sol(rpc)]
    contract Multicall3 {
        struct Call3 {
            address target;
            bool allowFailure;
            bytes callData;
        }

        struct Result {
            bool success;
            bytes returnData;
        }

        function aggregate3(Call3[] calldata calls) external view returns (Result[] memory returnData);
    }

    #[sol(rpc)]
    contract Erc20 {
        function name() public view returns (string);
        function symbol() public view returns (string);
        function decimals() public view returns (uint256);
        function totalSupply() public view returns (uint256);
        function balanceOf(address account) public view returns (uint256);
    }

    #[sol(rpc)]
    contract ConcentratedLiquidityPool {
        function factory() external view returns (address);
        function token0() external view returns (address);
        function token1() external view returns (address);
        function fee() external view returns (uint24);
        function liquidity() external view returns (uint128);
        // Return values are deliberately omitted: implementations disagree on
        // the tail of the tuple (Uniswap v3 carries an extra `feeProtocol`),
        // while the selector only depends on the inputs. The two leading words
        // we care about are decoded by hand.
        function slot0() external view;
    }

    #[sol(rpc)]
    contract Erc20Bytes32 {
        function name() public view returns (bytes32);
        function symbol() public view returns (bytes32);
    }

    #[sol(rpc)]
    contract Metrom {
        struct ResolvedFee {
            uint32 full;
            uint32 rebate;
            uint32 resolved;
        }

        struct RewardAmount {
            address token;
            uint256 amount;
        }

        struct DistributeRewardsBundle {
            bytes32 campaignId;
            bytes32 root;
            bytes32 data;
        }

        struct SetMinimumTokenRateBundle {
            address token;
            uint256 minimumRate;
        }

        function minimumRewardTokenRate(address token) external view returns (uint256 minimumRate);

        function minimumFeeTokenRate(address token) external view returns (uint256 minimumRate);

        function resolvedReimbursementFeeByCampaign(bytes32 campaignId)
            external
            view
            returns (ResolvedFee memory resolvedReimbursementFee);

        function distributeRewards(DistributeRewardsBundle[] calldata bundles) external;

        function setMinimumTokenRates(
            SetMinimumTokenRateBundle[] calldata rewardTokenBundles,
            SetMinimumTokenRateBundle[] calldata feeTokenBundles
        ) external;
    }
}

pub type RpcProvider = FillProvider<JoinFill<Identity, ChainIdFiller>, RootProvider>;
pub type MetromClient = Metrom::MetromInstance<Arc<RpcProvider>>;
pub type Multicall3Client = Multicall3::Multicall3Instance<Arc<RpcProvider>>;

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

/// `tower::Service` that round-robins JSON-RPC calls across multiple HTTP
/// transports. Combined with `RetryBackoffLayer`, a 429 (or other retriable
/// error) on one URL triggers a retry that lands on the next URL in the
/// rotation.
#[derive(Clone, Debug)]
pub struct RotatingHttp {
    transports: Arc<Vec<Http<reqwest::Client>>>,
    counter: Arc<AtomicUsize>,
}

impl RotatingHttp {
    pub fn new(urls: Vec<reqwest::Url>) -> anyhow::Result<Self> {
        if urls.is_empty() {
            return Err(anyhow!("At least one RPC URL is required"));
        }
        let client = reqwest::Client::builder()
            .timeout(RPC_HTTP_TIMEOUT)
            .build()
            .map_err(|err| anyhow!("Could not build HTTP client for RPC transport: {err}"))?;
        let transports = urls
            .into_iter()
            .map(|url| Http::with_client(client.clone(), url))
            .collect();
        Ok(Self {
            transports: Arc::new(transports),
            counter: Arc::new(AtomicUsize::new(0)),
        })
    }
}

impl Service<RequestPacket> for RotatingHttp {
    type Response = ResponsePacket;
    type Error = TransportError;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _: &mut TaskContext<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: RequestPacket) -> Self::Future {
        let i = self.counter.fetch_add(1, Ordering::Relaxed) % self.transports.len();
        let mut transport = self.transports[i].clone();
        Box::pin(async move { transport.call(req).await })
    }
}

/// `tower::Service` wrapper that gates every JSON-RPC call through a shared
/// `governor` rate limiter. Sits below the retry layer in the client stack so
/// retries are subject to the same quota and a hot retry storm cannot blow
/// past `max_rps`.
#[derive(Clone)]
pub struct RateLimitedTransport<S> {
    inner: S,
    rate_limiter: Arc<DefaultDirectRateLimiter>,
}

impl<S> RateLimitedTransport<S> {
    pub fn new(inner: S, max_rps: u32) -> anyhow::Result<Self> {
        let quota = NonZeroU32::new(max_rps)
            .with_context(|| format!("`max_rps` must be greater than zero, got {max_rps}"))?;
        Ok(Self {
            inner,
            rate_limiter: Arc::new(RateLimiter::direct(Quota::per_second(quota))),
        })
    }
}

impl<S> Service<RequestPacket> for RateLimitedTransport<S>
where
    S: Service<RequestPacket, Response = ResponsePacket, Error = TransportError>
        + Clone
        + Send
        + 'static,
    S::Future: Send + 'static,
{
    type Response = ResponsePacket;
    type Error = TransportError;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _: &mut TaskContext<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: RequestPacket) -> Self::Future {
        let mut inner = self.inner.clone();
        let rate_limiter = self.rate_limiter.clone();
        Box::pin(async move {
            rate_limiter.until_ready().await;
            inner.call(req).await
        })
    }
}

pub fn get_chain_http_provider(
    chain_id: i32,
    rpc_urls: Vec<String>,
    max_rps: u32,
) -> anyhow::Result<RpcProvider> {
    let urls: Vec<reqwest::Url> = rpc_urls
        .into_iter()
        .map(|url| {
            url.parse::<reqwest::Url>()
                .with_context(|| format!("Could not parse RPC URL {url}"))
        })
        .collect::<anyhow::Result<_>>()?;

    let rotating = RotatingHttp::new(urls)?;
    let rate_limited = RateLimitedTransport::new(rotating, max_rps)?;

    let client = RpcClient::builder()
        .layer(RetryBackoffLayer::new_with_policy(
            3,
            500,
            u64::MAX,
            ExtendedRetryPolicy::default(),
        ))
        .transport(rate_limited, false);

    Ok(ProviderBuilder::new()
        .disable_recommended_fillers()
        .filler(ChainIdFiller::new(Some(chain_id as u64)))
        .connect_client(client))
}
