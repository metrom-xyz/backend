use alloy::{network::Ethereum, sol};

use crate::clients::{RetryableReqwestProvider, RetryableReqwestTransport};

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
    }

    #[sol(rpc)]
    contract Erc20Bytes32 {
        function name() public view returns (bytes32);
        function symbol() public view returns (bytes32);
    }

    #[sol(rpc)]
    contract Metrom {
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

        function distributeRewards(DistributeRewardsBundle[] calldata bundles) external;

        function setMinimumTokenRates(
            SetMinimumTokenRateBundle[] calldata rewardTokenBundles,
            SetMinimumTokenRateBundle[] calldata feeTokenBundles
        ) external;
    }
}

pub type MetromClient =
    Metrom::MetromInstance<RetryableReqwestTransport, RetryableReqwestProvider, Ethereum>;
pub type Multicall3Client =
    Multicall3::Multicall3Instance<RetryableReqwestTransport, RetryableReqwestProvider, Ethereum>;
