use std::sync::Arc;

use alloy::sol;

use crate::clients::MetromProvider;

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
            RewardAmount[] reimbursementFees;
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

pub type MetromClient = Metrom::MetromInstance<Arc<MetromProvider>>;
pub type Multicall3Client = Multicall3::Multicall3Instance<Arc<MetromProvider>>;
