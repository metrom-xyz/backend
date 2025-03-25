use alloy::primitives::{Address, B256};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(tag = "type")]
#[serde(rename_all = "kebab-case")]
pub enum AmmPoolIdAlgorithm {
    // Uni v3 style (salt is keccak256(abi.encode(token0, token1, fee),
    // with fees being fixed tiers
    DeterministicFeeTiersAddress {
        deployer: Address,
        init_code_hash: B256,
        fee_tiers: Vec<u32>,
    },
    // Algebra integral style (salt is keccak256(abi.encode(token0, token1)
    DynamicFeeAddress {
        deployer: Address,
        init_code_hash: B256,
    },
}
