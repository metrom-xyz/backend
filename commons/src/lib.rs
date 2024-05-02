mod types;

use thiserror::Error;
pub use types::*;

use ethers::{
    abi::{AbiEncode, Tokenizable},
    types::U256,
    utils::keccak256,
};

#[derive(Error, Debug)]
pub enum NewMerkleTreeError {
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

pub struct MerkleTree {
    inner: Vec<Bytes32>,
    leaves_amount: usize,
}

impl MerkleTree {
    pub fn new(claims: &Vec<Claim>) -> Result<Self, NewMerkleTreeError> {
        if claims.is_empty() {
            Err(NewMerkleTreeError::Empty)?;
        }

        let mut initial_nodes = claims.into_iter().map(hash_claim).collect::<Vec<Bytes32>>();
        initial_nodes.sort();

        let initial_nodes_len = initial_nodes.len();
        let tree_size = initial_nodes_len * 2 - 1;
        let mut tree = vec![Bytes32::zero(); tree_size - initial_nodes_len];

        for node in initial_nodes.into_iter().rev() {
            tree.push(node);
        }

        for i in (0..tree_size - initial_nodes_len).rev() {
            let a = &tree[i * 2 + 2];
            let b = &tree[i * 2 + 1];
            tree[i] = Bytes32::new(keccak256(if a < b { a.concat(b) } else { b.concat(a) }));
        }

        Ok(Self {
            inner: tree,
            leaves_amount: initial_nodes_len,
        })
    }

    pub fn root(&self) -> Bytes32 {
        self.inner.first().unwrap().clone()
    }

    pub fn nodes_amount(&self) -> usize {
        self.inner.len()
    }

    pub fn proof(&self, claim: &Claim) -> Result<Vec<Bytes32>, GetMerkleProofError> {
        let mut proof = vec![];

        if self.nodes_amount() == 1 {
            Ok(proof)
        } else {
            let hashed_claim = hash_claim(claim);
            let nodes_amount = self.nodes_amount();
            for mut i in nodes_amount - 1 - self.leaves_amount..nodes_amount {
                let hashed_leaf = self
                    .inner
                    .get(i)
                    .ok_or(GetMerkleProofError::GetAtIndex(i))?
                    .clone();
                if hashed_leaf == hashed_claim {
                    while i > 0 {
                        let sibling_index = sibling_index(i);
                        let sibling = self
                            .inner
                            .get(sibling_index)
                            .ok_or(GetMerkleProofError::SiblingIndex(sibling_index))?
                            .clone();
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

fn hash_claim(claim: &Claim) -> Bytes32 {
    let encoded = [
        claim.account.into_token(),
        claim.token.into_token(),
        U256::from_big_endian(&claim.amount.to_bytes_be()).into_token(),
    ]
    .encode();
    Bytes32::new(keccak256(keccak256(encoded)))
}

fn parent_index(i: usize) -> usize {
    (i - 1) / 2
}

fn sibling_index(i: usize) -> usize {
    ((i as i32) - ((-1i32).pow(i as u32 % 2))) as usize
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_claim_hash() {
        assert_eq!(
            hash_claim(&Claim {
                chain_id: "1".parse::<BigUint>().unwrap(),
                campaign_id: "0x01".parse::<Bytes>().unwrap(),
                account: "0x0000000000000000000000000000000000000001"
                    .parse::<Address>()
                    .unwrap(),
                token: "0x0000000000000000000000000000000000000002"
                    .parse::<Address>()
                    .unwrap(),
                amount: "10".parse::<BigUint>().unwrap(),
            }),
            "0x6eff46370c586e68ae631c40f66f2bd5f5a84741fc34dce5df36d1faa90efeaf"
                .parse::<Bytes32>()
                .unwrap()
        )
    }

    #[test]
    fn test_merkle_tree_1_leaf() {
        let claim = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes>().unwrap(),
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            token: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: "10".parse::<BigUint>().unwrap(),
        };

        let tree = MerkleTree::new(&vec![claim]).unwrap();

        assert_eq!(tree.nodes_amount(), 1);
        assert_eq!(
            tree.root(),
            "0x6eff46370c586e68ae631c40f66f2bd5f5a84741fc34dce5df36d1faa90efeaf"
                .parse::<Bytes32>()
                .unwrap()
        )
    }

    #[test]
    fn test_merkle_tree_2_leaves() {
        let claim1 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes>().unwrap(),
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            token: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: "10".parse::<BigUint>().unwrap(),
        };

        let claim2 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes>().unwrap(),
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            token: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: "1000".parse::<BigUint>().unwrap(),
        };

        let tree = MerkleTree::new(&vec![claim1, claim2]).unwrap();

        assert_eq!(tree.nodes_amount(), 3);
        assert_eq!(
            tree.root(),
            "0xfe938e1954d602ff32838ec331eabd7e2aa98fd24546db395ae9f4d91f53027b"
                .parse::<Bytes32>()
                .unwrap()
        )
    }

    #[test]
    fn test_merkle_tree_3_leaves() {
        let claim1 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes>().unwrap(),
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            token: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: "10".parse::<BigUint>().unwrap(),
        };

        let claim2 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes>().unwrap(),
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            token: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: "1000".parse::<BigUint>().unwrap(),
        };

        let claim3 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes>().unwrap(),
            account: "0x0000000000000000000000000000000000000005"
                .parse::<Address>()
                .unwrap(),
            token: "0x0000000000000000000000000000000000000006"
                .parse::<Address>()
                .unwrap(),
            amount: "100".parse::<BigUint>().unwrap(),
        };

        let tree = MerkleTree::new(&vec![claim1, claim2, claim3]).unwrap();

        assert_eq!(tree.nodes_amount(), 5);
        assert_eq!(
            tree.root(),
            "0xf40f98cce2f96adda451810e1f9003a301b35a627e16a228630a0ed1191091e2"
                .parse::<Bytes32>()
                .unwrap()
        )
    }

    #[test]
    fn test_merkle_tree_get_proof_1_leaf() {
        let claim1 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes>().unwrap(),
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            token: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: "10".parse::<BigUint>().unwrap(),
        };

        let tree = MerkleTree::new(&vec![claim1.clone()]).unwrap();
        let proof = tree.proof(&claim1).unwrap();

        assert!(proof.is_empty());
    }

    #[test]
    fn test_merkle_tree_get_proof_2_leaves() {
        let claim1 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes>().unwrap(),
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            token: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: "10".parse::<BigUint>().unwrap(),
        };

        let claim2 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes>().unwrap(),
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            token: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: "1000".parse::<BigUint>().unwrap(),
        };

        let tree = MerkleTree::new(&vec![claim1.clone(), claim2.clone()]).unwrap();
        let proof = tree.proof(&claim2).unwrap();

        assert_eq!(proof.len(), 1);
        assert_eq!(proof.first().unwrap().clone(), hash_claim(&claim1))
    }

    #[test]
    fn test_merkle_tree_get_proof_3_leaves() {
        let claim1 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes>().unwrap(),
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            token: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: "10".parse::<BigUint>().unwrap(),
        };

        let claim2 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes>().unwrap(),
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            token: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: "1000".parse::<BigUint>().unwrap(),
        };

        let claim3 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes>().unwrap(),
            account: "0x0000000000000000000000000000000000000005"
                .parse::<Address>()
                .unwrap(),
            token: "0x0000000000000000000000000000000000000006"
                .parse::<Address>()
                .unwrap(),
            amount: "100".parse::<BigUint>().unwrap(),
        };

        let tree = MerkleTree::new(&vec![claim1.clone(), claim2.clone(), claim3.clone()]).unwrap();
        let proof = tree.proof(&claim3).unwrap();

        assert_eq!(proof.len(), 2);
        assert_eq!(proof.get(0).unwrap().clone(), hash_claim(&claim1));
        assert_eq!(proof.get(1).unwrap().clone(), hash_claim(&claim2));
    }

    #[test]
    fn test_merkle_tree_get_proof_4_leaves() {
        let claim1 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes>().unwrap(),
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            token: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: "10".parse::<BigUint>().unwrap(),
        };

        let claim2 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes>().unwrap(),
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            token: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: "1000".parse::<BigUint>().unwrap(),
        };

        let claim3 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes>().unwrap(),
            account: "0x0000000000000000000000000000000000000005"
                .parse::<Address>()
                .unwrap(),
            token: "0x0000000000000000000000000000000000000006"
                .parse::<Address>()
                .unwrap(),
            amount: "100".parse::<BigUint>().unwrap(),
        };

        let claim4 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes>().unwrap(),
            account: "0x0000000000000000000000000000000000000007"
                .parse::<Address>()
                .unwrap(),
            token: "0x0000000000000000000000000000000000000008"
                .parse::<Address>()
                .unwrap(),
            amount: "150".parse::<BigUint>().unwrap(),
        };

        let tree = MerkleTree::new(&vec![claim1, claim2, claim3.clone(), claim4.clone()]).unwrap();
        let proof = tree.proof(&claim4).unwrap();

        assert_eq!(
            tree.root(),
            "0x865952361ade49aee7a6a968a22ce48d373e4f9adf78a80aab658ce1dae5884c"
                .parse::<Bytes32>()
                .unwrap()
        );
        assert_eq!(proof.len(), 2);
        assert_eq!(
            proof.get(0).unwrap().clone(),
            "0xd0312258c2e747cd3cfafd6da995bf9b98e528d71cca8118023c7fb7706cd985"
                .parse::<Bytes32>()
                .unwrap()
        );
        assert_eq!(
            proof.get(1).unwrap().clone(),
            "0x0f111051e78245d9dc7d06085c76bbd34e6c73fc9fcf4553f5195a5253378a0e"
                .parse::<Bytes32>()
                .unwrap()
        );
    }
}
