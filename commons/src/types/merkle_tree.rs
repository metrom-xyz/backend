use alloy::{
    hex::ToHexExt,
    primitives::{B256, Bytes, U256, keccak256, ruint::FromUintError},
    sol_types::{
        SolType,
        sol_data::{Address as SolAddress, Uint as SolUint},
    },
};
use bcs::to_bytes;
use serde::Serialize;
use thiserror::Error;

use crate::types::{address::Address, chain_type::ChainType};

#[derive(Clone, Debug, PartialEq)]
pub struct RewardAssignment {
    pub account: Address,
    pub asset: Address,
    pub amount: U256,
}

#[derive(Error, Debug)]
pub enum AbiEncodeRewardAssignmentError {
    #[error("Not an EVM account: {0}")]
    Account(Address),
    #[error("Not an EVM asset: {0}")]
    Asset(Address),
}

fn abi_encode_reward_assignment(
    reward_assignment: &RewardAssignment,
) -> Result<Vec<u8>, Box<dyn std::error::Error + Sync + Send>> {
    let account = reward_assignment
        .account
        .as_b160()
        .map_err(|_| AbiEncodeRewardAssignmentError::Account(reward_assignment.account))?;
    let asset = reward_assignment
        .asset
        .as_b160()
        .map_err(|_| AbiEncodeRewardAssignmentError::Asset(reward_assignment.asset))?;

    type Tuple = (SolAddress, SolAddress, SolUint<256>);
    Ok(Tuple::abi_encode(&(
        account,
        asset,
        reward_assignment.amount,
    )))
}

#[derive(Error, Debug)]
pub enum BcsEncodeRewardAssignmentError {
    #[error("Invalid address length for Aptos chain")]
    AddressFormat(#[source] anyhow::Error),
    #[error("Could not BCS encode amount")]
    Amount(U256, #[source] FromUintError<u64>),
    #[error("Could not BCS encode data")]
    ToBytes(#[source] bcs::Error),
}

fn bcs_encode_reward_assignment(
    reward_assignment: &RewardAssignment,
) -> Result<Vec<u8>, Box<dyn std::error::Error + Sync + Send>> {
    #[derive(Serialize)]
    struct Encoded {
        account: [u8; 32],
        asset: [u8; 32],
        amount: u64,
    }

    let encoded = to_bytes(&Encoded {
        account: reward_assignment
            .account
            .as_b256()
            .map_err(BcsEncodeRewardAssignmentError::AddressFormat)?
            .0
            .0,
        asset: reward_assignment
            .asset
            .as_b256()
            .map_err(BcsEncodeRewardAssignmentError::AddressFormat)?
            .0
            .0,
        amount: reward_assignment
            .amount
            .try_into()
            .map_err(|err| BcsEncodeRewardAssignmentError::Amount(reward_assignment.amount, err))?,
    })
    .map_err(BcsEncodeRewardAssignmentError::ToBytes)?;

    Ok(encoded)
}

#[derive(Error, Debug)]
pub enum SvmEncodeRewardAssignmentError {
    #[error("Invalid address length for Solana chain")]
    AddressFormat(#[source] anyhow::Error),
    #[error("Could not convert amount to u64")]
    AmountToU64(U256, #[source] FromUintError<u64>),
}

fn svm_encode_reward_assignment(
    reward_assignment: &RewardAssignment,
) -> Result<Vec<u8>, Box<dyn std::error::Error + Sync + Send>> {
    let mut encoded = [0u8; 72];
    encoded[0..32].copy_from_slice(
        &reward_assignment
            .account
            .as_b256()
            .map_err(SvmEncodeRewardAssignmentError::AddressFormat)?
            .0
            .0,
    );
    encoded[32..64].copy_from_slice(
        &reward_assignment
            .asset
            .as_b256()
            .map_err(SvmEncodeRewardAssignmentError::AddressFormat)?
            .0
            .0,
    );

    let amount: u64 = reward_assignment.amount.try_into().map_err(|err| {
        SvmEncodeRewardAssignmentError::AmountToU64(reward_assignment.amount, err)
    })?;
    encoded[64..72].copy_from_slice(&amount.to_le_bytes());

    Ok(encoded.to_vec())
}

#[derive(Error, Debug)]
pub enum SuiEncodeRewardAssignmentError {
    #[error("Asset {0} is not a tagged Sui coin type")]
    AssetNotTagged(Address),
    #[error("Invalid owner address for Sui chain")]
    OwnerFormat(#[source] anyhow::Error),
    #[error("Could not convert amount {0} to u64")]
    AmountToU64(U256, #[source] FromUintError<u64>),
    #[error("Could not BCS encode data")]
    ToBytes(#[source] bcs::Error),
}

fn sui_encode_reward_assignment(
    reward_assignment: &RewardAssignment,
) -> Result<Vec<u8>, Box<dyn std::error::Error + Sync + Send>> {
    if !matches!(reward_assignment.asset, Address::B256Tagged { .. }) {
        return Err(SuiEncodeRewardAssignmentError::AssetNotTagged(reward_assignment.asset).into());
    }

    let owner = reward_assignment
        .account
        .as_b256()
        .map_err(SuiEncodeRewardAssignmentError::OwnerFormat)?
        .0
        .0;
    let token = reward_assignment.asset.encode_hex();
    let amount: u64 = reward_assignment.amount.try_into().map_err(|err| {
        SuiEncodeRewardAssignmentError::AmountToU64(reward_assignment.amount, err)
    })?;

    let mut out = to_bytes(&owner).map_err(SuiEncodeRewardAssignmentError::ToBytes)?;
    out.extend(to_bytes(&token).map_err(SuiEncodeRewardAssignmentError::ToBytes)?);
    out.extend(to_bytes(&amount).map_err(SuiEncodeRewardAssignmentError::ToBytes)?);
    Ok(out)
}

fn encode_reward_assignment(
    target_chain_type: ChainType,
    reward_assignment: &RewardAssignment,
) -> Result<Vec<u8>, Box<dyn std::error::Error + Sync + Send>> {
    match target_chain_type {
        ChainType::Evm => abi_encode_reward_assignment(reward_assignment),
        ChainType::Aptos => bcs_encode_reward_assignment(reward_assignment),
        ChainType::Svm => svm_encode_reward_assignment(reward_assignment),
        ChainType::Sui => sui_encode_reward_assignment(reward_assignment),
    }
}

fn parent_index(i: usize) -> usize {
    (i - 1) / 2
}

fn sibling_index(i: usize) -> usize {
    ((i as i32) - ((-1i32).pow(i as u32 % 2))) as usize
}

#[derive(Error, Debug)]
pub enum NewRawMerkleTreeError {
    #[error("Empty leaves array passed")]
    Empty,
    #[error("Could not encode reward assignment")]
    EncodeRewardAssignment(#[source] Box<dyn std::error::Error + Sync + Send>),
}

#[derive(Error, Debug)]
pub enum GetMerkleProofError {
    #[error("Could not encode reward assignment")]
    EncodeRewardAssignment(#[source] Box<dyn std::error::Error + Sync + Send>),
    #[error("Could not get node at index {0}")]
    GetAtIndex(usize),
    #[error("Could not get sibling node at index {0}")]
    SiblingIndex(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct MerkleTree {
    pub chain_type: ChainType,
    pub nodes: Vec<B256>,
}

impl MerkleTree {
    pub fn new(
        chain_type: ChainType,
        reward_assignments: &[RewardAssignment],
    ) -> Result<Self, NewRawMerkleTreeError> {
        let reward_assignments_len = reward_assignments.len();
        if reward_assignments_len == 0 {
            Err(NewRawMerkleTreeError::Empty)?;
        }

        let mut initial_nodes = vec![];
        for reward_assignment in reward_assignments.iter() {
            initial_nodes.push(keccak256(keccak256(
                encode_reward_assignment(chain_type, reward_assignment)
                    .map_err(NewRawMerkleTreeError::EncodeRewardAssignment)?,
            )))
        }
        initial_nodes.sort();

        let tree_size = reward_assignments_len * 2 - 1;
        let mut nodes = vec![B256::ZERO; tree_size - reward_assignments_len];

        for node in initial_nodes.into_iter().rev() {
            nodes.push(node);
        }

        for i in (0..tree_size - reward_assignments_len).rev() {
            let a: Bytes = nodes[i * 2 + 2].into();
            let b: Bytes = nodes[i * 2 + 1].into();
            nodes[i] = keccak256(if a < b {
                [a, b].concat()
            } else {
                [b, a].concat()
            });
        }

        Ok(Self { chain_type, nodes })
    }

    pub fn proof(
        &self,
        reward_assignment: &RewardAssignment,
    ) -> Result<Vec<B256>, GetMerkleProofError> {
        let mut proof = vec![];

        if self.nodes_amount() == 1 {
            Ok(proof)
        } else {
            let hashed_reward_assignment = keccak256(keccak256(
                encode_reward_assignment(self.chain_type, reward_assignment)
                    .map_err(GetMerkleProofError::EncodeRewardAssignment)?,
            ));
            let nodes_amount = self.nodes_amount();
            let leaves_amount = self.leaves_amount();
            for mut i in nodes_amount - 1 - leaves_amount..nodes_amount {
                let hashed_leaf = *self
                    .nodes
                    .get(i)
                    .ok_or(GetMerkleProofError::GetAtIndex(i))?;
                if hashed_leaf == hashed_reward_assignment {
                    while i > 0 {
                        let sibling_index = sibling_index(i);
                        let sibling = *self
                            .nodes
                            .get(sibling_index)
                            .ok_or(GetMerkleProofError::SiblingIndex(sibling_index))?;
                        proof.push(sibling);
                        i = parent_index(i);
                    }

                    break;
                }
            }

            Ok(proof)
        }
    }

    pub fn root(&self) -> B256 {
        *self.nodes.first().unwrap()
    }

    pub fn nodes_amount(&self) -> usize {
        self.nodes.len()
    }

    pub fn leaves_amount(&self) -> usize {
        self.nodes_amount().div_ceil(2)
    }
}

#[cfg(test)]
mod test {
    use alloy::hex::ToHexExt;

    use super::*;

    #[test]
    fn test_abi_reward_assignment_hash() {
        assert_eq!(
            keccak256(keccak256(
                encode_reward_assignment(
                    ChainType::Evm,
                    &RewardAssignment {
                        account: "0x0000000000000000000000000000000000000001"
                            .parse::<Address>()
                            .unwrap(),
                        asset: "0x0000000000000000000000000000000000000002"
                            .parse::<Address>()
                            .unwrap(),
                        amount: U256::from(10),
                    }
                )
                .unwrap()
            )),
            "0x6eff46370c586e68ae631c40f66f2bd5f5a84741fc34dce5df36d1faa90efeaf"
                .parse::<B256>()
                .unwrap()
        )
    }

    #[test]
    fn test_merkle_tree_1_leaf() {
        let reward_assignment = RewardAssignment {
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            asset: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(10),
        };

        let tree = MerkleTree::new(ChainType::Evm, &[reward_assignment]).unwrap();

        assert_eq!(tree.nodes_amount(), 1);
        assert_eq!(
            tree.root(),
            "0x6eff46370c586e68ae631c40f66f2bd5f5a84741fc34dce5df36d1faa90efeaf"
                .parse::<B256>()
                .unwrap()
        )
    }

    #[test]
    fn test_merkle_tree_2_leaves() {
        let reward_assignment1 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            asset: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(10),
        };

        let reward_assignment2 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            asset: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(1000),
        };

        let tree =
            MerkleTree::new(ChainType::Evm, &[reward_assignment1, reward_assignment2]).unwrap();

        assert_eq!(tree.nodes_amount(), 3);
        assert_eq!(
            tree.root(),
            "0xfe938e1954d602ff32838ec331eabd7e2aa98fd24546db395ae9f4d91f53027b"
                .parse::<B256>()
                .unwrap()
        )
    }

    #[test]
    fn test_merkle_tree_3_leaves() {
        let reward_assignment1 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            asset: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(10),
        };

        let reward_assignment2 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            asset: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(1000),
        };

        let reward_assignment3 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000005"
                .parse::<Address>()
                .unwrap(),
            asset: "0x0000000000000000000000000000000000000006"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(100),
        };

        let tree = MerkleTree::new(
            ChainType::Evm,
            &[reward_assignment1, reward_assignment2, reward_assignment3],
        )
        .unwrap();

        assert_eq!(tree.nodes_amount(), 5);
        assert_eq!(
            tree.root(),
            "0xf40f98cce2f96adda451810e1f9003a301b35a627e16a228630a0ed1191091e2"
                .parse::<B256>()
                .unwrap()
        )
    }

    #[test]
    fn test_merkle_tree_get_proof_1_leaf() {
        let reward_assignment1 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            asset: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(10),
        };

        let tree =
            MerkleTree::new(ChainType::Evm, std::slice::from_ref(&reward_assignment1)).unwrap();
        let proof = tree.proof(&reward_assignment1).unwrap();

        assert!(proof.is_empty());
    }

    #[test]
    fn test_merkle_tree_get_proof_2_leaves() {
        let reward_assignment1 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            asset: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(10),
        };

        let reward_assignment2 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            asset: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(1000),
        };

        let tree = MerkleTree::new(
            ChainType::Evm,
            &[reward_assignment1.clone(), reward_assignment2.clone()],
        )
        .unwrap();
        let proof = tree.proof(&reward_assignment2).unwrap();

        assert_eq!(proof.len(), 1);
        assert_eq!(
            proof.first().unwrap().clone(),
            keccak256(keccak256(
                encode_reward_assignment(ChainType::Evm, &reward_assignment1).unwrap()
            ))
        );
    }

    #[test]
    fn test_merkle_tree_get_proof_3_leaves() {
        let reward_assignment1 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            asset: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(10),
        };

        let reward_assignment2 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            asset: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(1000),
        };

        let reward_assignment3 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000005"
                .parse::<Address>()
                .unwrap(),
            asset: "0x0000000000000000000000000000000000000006"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(100),
        };

        let tree = MerkleTree::new(
            ChainType::Evm,
            &[
                reward_assignment1.clone(),
                reward_assignment2.clone(),
                reward_assignment3.clone(),
            ],
        )
        .unwrap();
        let proof = tree.proof(&reward_assignment3).unwrap();

        assert_eq!(proof.len(), 2);
        let mut proof_iter = proof.into_iter();
        assert_eq!(
            proof_iter.next().unwrap(),
            keccak256(keccak256(
                encode_reward_assignment(ChainType::Evm, &reward_assignment1).unwrap()
            ))
        );
        assert_eq!(
            proof_iter.next().unwrap(),
            keccak256(keccak256(
                encode_reward_assignment(ChainType::Evm, &reward_assignment2).unwrap()
            ))
        );
    }

    #[test]
    fn test_merkle_tree_get_proof_4_leaves() {
        let reward_assignment1 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            asset: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(10),
        };

        let reward_assignment2 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            asset: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(1000),
        };

        let reward_assignment3 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000005"
                .parse::<Address>()
                .unwrap(),
            asset: "0x0000000000000000000000000000000000000006"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(100),
        };

        let reward_assignment4 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000007"
                .parse::<Address>()
                .unwrap(),
            asset: "0x0000000000000000000000000000000000000008"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(150),
        };

        let tree = MerkleTree::new(
            ChainType::Evm,
            &[
                reward_assignment1,
                reward_assignment2,
                reward_assignment3.clone(),
                reward_assignment4.clone(),
            ],
        )
        .unwrap();
        let proof = tree.proof(&reward_assignment4).unwrap();

        assert_eq!(
            tree.root(),
            "0x865952361ade49aee7a6a968a22ce48d373e4f9adf78a80aab658ce1dae5884c"
                .parse::<B256>()
                .unwrap()
        );

        assert_eq!(proof.len(), 2);

        let mut proof_iter = proof.into_iter();
        assert_eq!(
            proof_iter.next().unwrap().clone(),
            "0xd0312258c2e747cd3cfafd6da995bf9b98e528d71cca8118023c7fb7706cd985"
                .parse::<B256>()
                .unwrap()
        );
        assert_eq!(
            proof_iter.next().unwrap().clone(),
            "0x0f111051e78245d9dc7d06085c76bbd34e6c73fc9fcf4553f5195a5253378a0e"
                .parse::<B256>()
                .unwrap()
        );
    }

    #[test]
    fn test_bcs_reward_assignment_encode() {
        assert_eq!(
            encode_reward_assignment(
                ChainType::Aptos,
                &RewardAssignment {
                    account: "0x0000000000000000000000000000000000000000000000000000000000000001"
                        .parse::<Address>()
                        .unwrap(),
                    asset: "0x0000000000000000000000000000000000000000000000000000000000000002"
                        .parse::<Address>()
                        .unwrap(),
                    amount: U256::from(10),
                }
            )
            .unwrap()
            .encode_hex_with_prefix(),
            "0x000000000000000000000000000000000000000000000000000000000000000100000000000000000000000000000000000000000000000000000000000000020a00000000000000"
        );
    }
}
