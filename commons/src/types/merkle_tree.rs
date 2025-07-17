use alloy::{
    primitives::{Address, B256, Bytes, U256, keccak256},
    sol_types::{
        SolType,
        sol_data::{Address as SolAddress, Uint as SolUint},
    },
};
use postgres_types::{FromSql, ToSql};
use serde::Serialize;
use thiserror::Error;

use crate::subgraphs::SerdeU256;

#[derive(Clone, Debug, PartialEq)]
pub struct RewardAssignment {
    pub account: Address,
    pub token_address: Address,
    pub amount: U256,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Leaf {
    pub account: Address,
    pub token_address: Address,
    pub amount: SerdeU256,
}

pub fn reward_assignments_to_leaves(reward_assignments: &[RewardAssignment]) -> Vec<Leaf> {
    reward_assignments
        .iter()
        .map(|reward_assignment| Leaf {
            account: reward_assignment.account,
            token_address: reward_assignment.token_address,
            amount: reward_assignment.amount.into(),
        })
        .collect::<Vec<Leaf>>()
}

fn hash_reward_assignment(reward_assignment: &RewardAssignment) -> B256 {
    type Tuple = (SolAddress, SolAddress, SolUint<256>);
    keccak256(keccak256(Tuple::abi_encode(&(
        reward_assignment.account,
        reward_assignment.token_address,
        reward_assignment.amount,
    ))))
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
}

#[derive(Error, Debug)]
pub enum GetMerkleProofError {
    #[error("Could not get node at index {0}")]
    GetAtIndex(usize),
    #[error("Could not get sibling node at index {0}")]
    SiblingIndex(usize),
}

#[derive(Clone, Debug, FromSql, ToSql, PartialEq)]
#[postgres(transparent)]
pub struct MerkleTree(Vec<B256>);

impl MerkleTree {
    pub fn from_nodes(nodes: Vec<B256>) -> Self {
        Self(nodes)
    }

    pub fn from_reward_assignments(
        reward_assignments: &[RewardAssignment],
    ) -> Result<Self, NewRawMerkleTreeError> {
        let reward_assignments_len = reward_assignments.len();
        if reward_assignments_len == 0 {
            Err(NewRawMerkleTreeError::Empty)?;
        }

        let mut initial_nodes = vec![];
        for reward_assignment in reward_assignments.iter() {
            initial_nodes.push(hash_reward_assignment(reward_assignment))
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

        Ok(Self(nodes))
    }

    pub fn root(&self) -> B256 {
        *self.0.first().unwrap()
    }

    pub fn nodes_amount(&self) -> usize {
        self.0.len()
    }

    pub fn leaves_amount(&self) -> usize {
        self.nodes_amount().div_ceil(2)
    }

    pub fn proof(
        &self,
        reward_assignment: &RewardAssignment,
    ) -> Result<Vec<B256>, GetMerkleProofError> {
        let mut proof = vec![];

        if self.nodes_amount() == 1 {
            Ok(proof)
        } else {
            let hashed_reward_assignment = hash_reward_assignment(reward_assignment);
            let nodes_amount = self.nodes_amount();
            let leaves_amount = self.leaves_amount();
            for mut i in nodes_amount - 1 - leaves_amount..nodes_amount {
                let hashed_leaf = *self.0.get(i).ok_or(GetMerkleProofError::GetAtIndex(i))?;
                if hashed_leaf == hashed_reward_assignment {
                    while i > 0 {
                        let sibling_index = sibling_index(i);
                        let sibling = *self
                            .0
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
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_reward_assignment_hash() {
        assert_eq!(
            hash_reward_assignment(&RewardAssignment {
                account: "0x0000000000000000000000000000000000000001"
                    .parse::<Address>()
                    .unwrap(),
                token_address: "0x0000000000000000000000000000000000000002"
                    .parse::<Address>()
                    .unwrap(),
                amount: U256::from(10),
            }),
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

        let tree = MerkleTree::from_reward_assignments(&[reward_assignment]).unwrap();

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
            MerkleTree::from_reward_assignments(&[reward_assignment1, reward_assignment2]).unwrap();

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

        let tree = MerkleTree::from_reward_assignments(&vec![
            reward_assignment1,
            reward_assignment2,
            reward_assignment3,
        ])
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

        let tree = MerkleTree::from_reward_assignments(&[reward_assignment1.clone()]).unwrap();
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

        let tree = MerkleTree::from_reward_assignments(&[
            reward_assignment1.clone(),
            reward_assignment2.clone(),
        ])
        .unwrap();
        let proof = tree.proof(&reward_assignment2).unwrap();

        assert_eq!(proof.len(), 1);
        assert_eq!(
            proof.first().unwrap().clone(),
            hash_reward_assignment(&reward_assignment1)
        )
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

        let tree = MerkleTree::from_reward_assignments(&vec![
            reward_assignment1.clone(),
            reward_assignment2.clone(),
            reward_assignment3.clone(),
        ])
        .unwrap();
        let proof = tree.proof(&reward_assignment3).unwrap();

        assert_eq!(proof.len(), 2);
        let mut proof_iter = proof.into_iter();
        assert_eq!(
            proof_iter.next().unwrap(),
            hash_reward_assignment(&reward_assignment1)
        );
        assert_eq!(
            proof_iter.next().unwrap(),
            hash_reward_assignment(&reward_assignment2)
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

        let tree = MerkleTree::from_reward_assignments(&vec![
            reward_assignment1,
            reward_assignment2,
            reward_assignment3.clone(),
            reward_assignment4.clone(),
        ])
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
}
