use std::array::TryFromSliceError;

use alloy::{dyn_abi::DynSolValue, primitives::keccak256};
use diesel::{
    deserialize::{self, FromSql, FromSqlRow},
    expression::AsExpression,
    pg::{Pg, PgValue},
    serialize::{self, ToSql},
    sql_types::Bytea,
};
use serde::Serialize;
use thiserror::Error;

use crate::types::{Address, BigUint, Bytes32, Claim};

use super::biguint::U256FromBigUintError;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Leaf {
    pub account: Address,
    pub token_address: Address,
    pub amount: BigUint,
}

pub fn claims_to_leaves(claims: &[Claim]) -> Vec<Leaf> {
    claims
        .iter()
        .map(|claim| Leaf {
            account: claim.account,
            token_address: claim.token_address,
            amount: claim.amount.clone(),
        })
        .collect::<Vec<Leaf>>()
}

#[derive(Error, Debug)]
pub enum HashClaimError {
    #[error("The claim amount is too large")]
    AmountTooLarge(#[source] U256FromBigUintError),
}

fn hash_claim(claim: &Claim) -> Result<Bytes32, HashClaimError> {
    let encoded = DynSolValue::Tuple(vec![
        DynSolValue::Address(*claim.account),
        DynSolValue::Address(*claim.token_address),
        DynSolValue::Uint(
            claim
                .amount
                .clone()
                .try_into()
                .map_err(HashClaimError::AmountTooLarge)?,
            256,
        ),
    ])
    .abi_encode();
    Ok(Bytes32(keccak256(keccak256(encoded)).0))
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
    #[error("An error occurred while hashing a claim")]
    HashClaim(#[source] HashClaimError),
}

#[derive(Error, Debug)]
pub enum GetMerkleProofError {
    #[error("An error occurred while hashing the claim")]
    HashClaim(#[source] HashClaimError),
    #[error("Could not get node at index {0}")]
    GetAtIndex(usize),
    #[error("Could not get sibling node at index {0}")]
    SiblingIndex(usize),
}

#[derive(FromSqlRow, AsExpression, Debug, Clone, Eq, PartialEq)]
#[diesel(sql_type = Bytea)]
pub struct RawMerkleTree(Vec<Bytes32>);

impl RawMerkleTree {
    pub fn from_nodes(nodes: Vec<Bytes32>) -> Self {
        Self(nodes)
    }

    pub fn from_claims(claims: &[Claim]) -> Result<Self, NewRawMerkleTreeError> {
        let claims_len = claims.len();
        if claims_len == 0 {
            Err(NewRawMerkleTreeError::Empty)?;
        }

        let mut initial_nodes = vec![];
        for claim in claims.iter() {
            initial_nodes.push(hash_claim(claim).map_err(NewRawMerkleTreeError::HashClaim)?)
        }
        initial_nodes.sort();

        let tree_size = claims_len * 2 - 1;
        let mut nodes = vec![Bytes32::zero(); tree_size - claims_len];

        for node in initial_nodes.into_iter().rev() {
            nodes.push(node);
        }

        for i in (0..tree_size - claims_len).rev() {
            let a = &nodes[i * 2 + 2];
            let b = &nodes[i * 2 + 1];
            nodes[i] = Bytes32(keccak256(if a < b { a.concat(b) } else { b.concat(a) }).0);
        }

        Ok(Self(nodes))
    }

    pub fn root(&self) -> Bytes32 {
        *self.0.first().unwrap()
    }

    pub fn nodes_amount(&self) -> usize {
        self.0.len()
    }

    pub fn leaves_amount(&self) -> usize {
        (self.nodes_amount() + 1) / 2
    }

    pub fn proof(&self, claim: &Claim) -> Result<Vec<Bytes32>, GetMerkleProofError> {
        let mut proof = vec![];

        if self.nodes_amount() == 1 {
            Ok(proof)
        } else {
            let hashed_claim = hash_claim(claim).map_err(GetMerkleProofError::HashClaim)?;
            let nodes_amount = self.nodes_amount();
            let leaves_amount = (nodes_amount + 1) / 2;
            for mut i in nodes_amount - 1 - leaves_amount..nodes_amount {
                let hashed_leaf = *self.0.get(i).ok_or(GetMerkleProofError::GetAtIndex(i))?;
                if hashed_leaf == hashed_claim {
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

#[derive(Error, Debug)]
pub enum RawMerkleTreeFromSqlError {
    #[error("Invalid bytes length {0} (must be divisible by 32)")]
    InvalidLength(usize),
    #[error("Invalid slice length, expected 32")]
    Slice(#[source] TryFromSliceError),
}

impl FromSql<Bytea, Pg> for RawMerkleTree {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        let bytes = <Vec<u8> as FromSql<Bytea, Pg>>::from_sql(bytes)?;
        let bytes_len = bytes.len();
        if bytes_len % 32 != 0 {
            Err(RawMerkleTreeFromSqlError::InvalidLength(bytes_len))?;
        }

        let mut nodes = vec![];

        let mut i = 0;
        while i != bytes_len {
            let node: [u8; 32] = bytes[i..i + 32]
                .try_into()
                .map_err(RawMerkleTreeFromSqlError::Slice)?;
            nodes.push(Bytes32(node));
            i += 32;
        }

        Ok(Self(nodes))
    }
}

impl ToSql<Bytea, Pg> for RawMerkleTree {
    fn to_sql<'b>(&'b self, out: &mut serialize::Output<'b, '_, Pg>) -> serialize::Result {
        let mut bytes = Vec::with_capacity(self.0.len() * 32);
        for node in self.0.iter() {
            bytes.extend_from_slice(node.as_slice());
        }
        <Vec<u8> as ToSql<Bytea, Pg>>::to_sql(&bytes, &mut out.reborrow())
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_claim_hash() {
        assert_eq!(
            hash_claim(&Claim {
                chain_id: "1".parse::<BigUint>().unwrap(),
                campaign_id: "0x01".parse::<Bytes32>().unwrap(),
                account: "0x0000000000000000000000000000000000000001"
                    .parse::<Address>()
                    .unwrap(),
                token_address: "0x0000000000000000000000000000000000000002"
                    .parse::<Address>()
                    .unwrap(),
                amount: "10".parse::<BigUint>().unwrap(),
            })
            .unwrap(),
            "0x6eff46370c586e68ae631c40f66f2bd5f5a84741fc34dce5df36d1faa90efeaf"
                .parse::<Bytes32>()
                .unwrap()
        )
    }

    #[test]
    fn test_merkle_tree_1_leaf() {
        let claim = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes32>().unwrap(),
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: "10".parse::<BigUint>().unwrap(),
        };

        let tree = RawMerkleTree::from_claims(&[claim]).unwrap();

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
            campaign_id: "0x01".parse::<Bytes32>().unwrap(),
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: "10".parse::<BigUint>().unwrap(),
        };

        let claim2 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes32>().unwrap(),
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: "1000".parse::<BigUint>().unwrap(),
        };

        let tree = RawMerkleTree::from_claims(&vec![claim1, claim2]).unwrap();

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
            campaign_id: "0x01".parse::<Bytes32>().unwrap(),
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: "10".parse::<BigUint>().unwrap(),
        };

        let claim2 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes32>().unwrap(),
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: "1000".parse::<BigUint>().unwrap(),
        };

        let claim3 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes32>().unwrap(),
            account: "0x0000000000000000000000000000000000000005"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000006"
                .parse::<Address>()
                .unwrap(),
            amount: "100".parse::<BigUint>().unwrap(),
        };

        let tree = RawMerkleTree::from_claims(&vec![claim1, claim2, claim3]).unwrap();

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
            campaign_id: "0x01".parse::<Bytes32>().unwrap(),
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: "10".parse::<BigUint>().unwrap(),
        };

        let tree = RawMerkleTree::from_claims(&[claim1.clone()]).unwrap();
        let proof = tree.proof(&claim1).unwrap();

        assert!(proof.is_empty());
    }

    #[test]
    fn test_merkle_tree_get_proof_2_leaves() {
        let claim1 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes32>().unwrap(),
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: "10".parse::<BigUint>().unwrap(),
        };

        let claim2 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes32>().unwrap(),
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: "1000".parse::<BigUint>().unwrap(),
        };

        let tree = RawMerkleTree::from_claims(&vec![claim1.clone(), claim2.clone()]).unwrap();
        let proof = tree.proof(&claim2).unwrap();

        assert_eq!(proof.len(), 1);
        assert_eq!(proof.first().unwrap().clone(), hash_claim(&claim1).unwrap())
    }

    #[test]
    fn test_merkle_tree_get_proof_3_leaves() {
        let claim1 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes32>().unwrap(),
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: "10".parse::<BigUint>().unwrap(),
        };

        let claim2 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes32>().unwrap(),
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: "1000".parse::<BigUint>().unwrap(),
        };

        let claim3 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes32>().unwrap(),
            account: "0x0000000000000000000000000000000000000005"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000006"
                .parse::<Address>()
                .unwrap(),
            amount: "100".parse::<BigUint>().unwrap(),
        };

        let tree =
            RawMerkleTree::from_claims(&vec![claim1.clone(), claim2.clone(), claim3.clone()])
                .unwrap();
        let proof = tree.proof(&claim3).unwrap();

        assert_eq!(proof.len(), 2);
        let mut proof_iter = proof.into_iter();
        assert_eq!(proof_iter.next().unwrap(), hash_claim(&claim1).unwrap());
        assert_eq!(proof_iter.next().unwrap(), hash_claim(&claim2).unwrap());
    }

    #[test]
    fn test_merkle_tree_get_proof_4_leaves() {
        let claim1 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes32>().unwrap(),
            account: "0x0000000000000000000000000000000000000001"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000002"
                .parse::<Address>()
                .unwrap(),
            amount: "10".parse::<BigUint>().unwrap(),
        };

        let claim2 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes32>().unwrap(),
            account: "0x0000000000000000000000000000000000000003"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000004"
                .parse::<Address>()
                .unwrap(),
            amount: "1000".parse::<BigUint>().unwrap(),
        };

        let claim3 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes32>().unwrap(),
            account: "0x0000000000000000000000000000000000000005"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000006"
                .parse::<Address>()
                .unwrap(),
            amount: "100".parse::<BigUint>().unwrap(),
        };

        let claim4 = Claim {
            chain_id: "1".parse::<BigUint>().unwrap(),
            campaign_id: "0x01".parse::<Bytes32>().unwrap(),
            account: "0x0000000000000000000000000000000000000007"
                .parse::<Address>()
                .unwrap(),
            token_address: "0x0000000000000000000000000000000000000008"
                .parse::<Address>()
                .unwrap(),
            amount: "150".parse::<BigUint>().unwrap(),
        };

        let tree =
            RawMerkleTree::from_claims(&vec![claim1, claim2, claim3.clone(), claim4.clone()])
                .unwrap();
        let proof = tree.proof(&claim4).unwrap();

        assert_eq!(
            tree.root(),
            "0x865952361ade49aee7a6a968a22ce48d373e4f9adf78a80aab658ce1dae5884c"
                .parse::<Bytes32>()
                .unwrap()
        );

        assert_eq!(proof.len(), 2);

        let mut proof_iter = proof.into_iter();
        assert_eq!(
            proof_iter.next().unwrap().clone(),
            "0xd0312258c2e747cd3cfafd6da995bf9b98e528d71cca8118023c7fb7706cd985"
                .parse::<Bytes32>()
                .unwrap()
        );
        assert_eq!(
            proof_iter.next().unwrap().clone(),
            "0x0f111051e78245d9dc7d06085c76bbd34e6c73fc9fcf4553f5195a5253378a0e"
                .parse::<Bytes32>()
                .unwrap()
        );
    }
}
