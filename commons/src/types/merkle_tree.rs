use std::array::TryFromSliceError;

use alloy::{
    primitives::{B256, Bytes, U256, keccak256, ruint::FromUintError},
    sol_types::{
        SolType,
        sol_data::{Address as SolAddress, Uint as SolUint},
    },
};
use thiserror::Error;

use crate::types::{address::Address, chain_type::ChainType};

#[derive(Clone, Debug, PartialEq)]
pub struct RewardAssignment {
    pub account: Address,
    pub token_address: Address,
    pub amount: U256,
}

#[derive(Error, Debug)]
pub enum AbiEncodeRewardAssignmentError {
    #[error("Not an EVM account: {0}")]
    Account(Address),
    #[error("Not an EVM token address: {0}")]
    TokenAddress(Address),
}

fn abi_encode_reward_assignment(
    reward_assignment: &RewardAssignment,
) -> Result<Vec<u8>, Box<dyn std::error::Error + Sync + Send>> {
    let account = reward_assignment
        .account
        .as_b160()
        .map_err(|_| AbiEncodeRewardAssignmentError::Account(reward_assignment.account))?;
    let token_address = reward_assignment.token_address.as_b160().map_err(|_| {
        AbiEncodeRewardAssignmentError::TokenAddress(reward_assignment.token_address)
    })?;

    type Tuple = (SolAddress, SolAddress, SolUint<256>);
    Ok(Tuple::abi_encode(&(
        account,
        token_address,
        reward_assignment.amount,
    )))
}

#[derive(Error, Debug)]
pub enum BcsEncodeRewardAssignmentError {
    #[error("Could not BCS encode account {0}")]
    Account(Address, #[source] BcsEncodeAddressError),
    #[error("Could not BCS encode token address {0}")]
    TokenAddress(Address, #[source] BcsEncodeAddressError),
    #[error("Could not BCS encode amount {0}")]
    Amount(U256, #[source] BcsEncodeU64Error),
}

fn bcs_encode_reward_assignment(
    reward_assignment: &RewardAssignment,
) -> Result<Vec<u8>, Box<dyn std::error::Error + Sync + Send>> {
    let mut encoded = [0u8; 32 + 32 + 8];
    encoded[0..32].copy_from_slice(
        &bcs_encode_address(reward_assignment.account).map_err(|err| {
            BcsEncodeRewardAssignmentError::Account(reward_assignment.account, err)
        })?,
    );
    encoded[32..64].copy_from_slice(
        &bcs_encode_address(reward_assignment.token_address).map_err(|err| {
            BcsEncodeRewardAssignmentError::Account(reward_assignment.token_address, err)
        })?,
    );
    encoded[64..72]
        .copy_from_slice(&bcs_encode_u64(reward_assignment.amount).map_err(|err| {
            BcsEncodeRewardAssignmentError::Amount(reward_assignment.amount, err)
        })?);
    Ok(encoded.to_vec())
}

#[derive(Error, Debug)]
pub enum BcsEncodeAddressError {
    #[error("Not a BCS compatible address: {0}")]
    Incompatible(Address),
    #[error("Error while trying to fit the address in 32 bytes: {0}")]
    Length(TryFromSliceError),
}

fn bcs_encode_address(address: Address) -> Result<[u8; 32], BcsEncodeAddressError> {
    let address = address
        .as_b256()
        .map_err(|_| BcsEncodeAddressError::Incompatible(address))?;
    let address = address.as_slice();
    address.try_into().map_err(BcsEncodeAddressError::Length)
}

#[derive(Error, Debug)]
pub enum BcsEncodeU64Error {
    #[error("Not a u64: {0}")]
    Incompatible(U256, #[source] FromUintError<u64>),
    #[error("Error while trying to fit the address in 32 bytes: {0}")]
    Length(TryFromSliceError),
}

fn bcs_encode_u64(value: U256) -> Result<[u8; 8], BcsEncodeU64Error> {
    let value: u64 = value
        .try_into()
        .map_err(|err| BcsEncodeU64Error::Incompatible(value, err))?;
    Ok(value.to_le_bytes())
}

fn encode_reward_assignment(
    target_chain_type: ChainType,
    reward_assignment: &RewardAssignment,
) -> Result<Vec<u8>, Box<dyn std::error::Error + Sync + Send>> {
    match target_chain_type {
        ChainType::Evm => abi_encode_reward_assignment(reward_assignment),
        ChainType::Aptos => bcs_encode_reward_assignment(reward_assignment),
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
                        token_address: "0x0000000000000000000000000000000000000002"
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
            token_address: "0x0000000000000000000000000000000000000002"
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
            token_address: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(10),
        };

        let reward_assignment2 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000004"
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
            token_address: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(10),
        };

        let reward_assignment2 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(1000),
        };

        let reward_assignment3 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000005"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000006"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(100),
        };

        let tree = MerkleTree::new(
            ChainType::Evm,
            &vec![reward_assignment1, reward_assignment2, reward_assignment3],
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
            token_address: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(10),
        };

        let tree = MerkleTree::new(ChainType::Evm, &[reward_assignment1.clone()]).unwrap();
        let proof = tree.proof(&reward_assignment1).unwrap();

        assert!(proof.is_empty());
    }

    #[test]
    fn test_merkle_tree_get_proof_2_leaves() {
        let reward_assignment1 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(10),
        };

        let reward_assignment2 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000004"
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
            token_address: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(10),
        };

        let reward_assignment2 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(1000),
        };

        let reward_assignment3 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000005"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000006"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(100),
        };

        let tree = MerkleTree::new(
            ChainType::Evm,
            &vec![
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
            token_address: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(10),
        };

        let reward_assignment2 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(1000),
        };

        let reward_assignment3 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000005"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000006"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(100),
        };

        let reward_assignment4 = RewardAssignment {
            account: "0x0000000000000000000000000000000000000007"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000008"
                .parse::<Address>()
                .unwrap(),
            amount: U256::from(150),
        };

        let tree = MerkleTree::new(
            ChainType::Evm,
            &vec![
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

    // TODO: test BCS encoding and proving
}
