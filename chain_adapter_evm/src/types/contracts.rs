use std::sync::Arc;

use alloy::{
    providers::{
        Identity, ProviderBuilder, RootProvider,
        fillers::{ChainIdFiller, FillProvider, JoinFill},
    },
    rpc::client::RpcClient,
    sol,
    transports::{
        TransportError,
        layers::{RateLimitRetryPolicy, RetryBackoffLayer, RetryPolicy},
    },
};
use anyhow::Context;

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
