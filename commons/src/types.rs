mod address;
pub mod bigdecimal;
mod bigint;
mod biguint;
mod bytes;
mod bytes32;
pub mod db_schema;
mod models;
mod raw_merkle_tree;
mod tx;

use chrono::NaiveDateTime;
use warp::reject::Reject;

pub use address::Address;

pub use bigint::{BigInt, BigIntFromSqlError};

pub use biguint::{
    BigUint, BigUintFromBigIntError, BigUintFromSqlError, BigUintToSqlError,
    NaiveDateTimeFromBigUintError,
};

pub use bigdecimal::BigDecimal;

pub use bytes::Bytes;
pub use bytes32::{Bytes32, Bytes32FromSqlError, Bytes32FromStringError};

pub use raw_merkle_tree::{
    claims_to_leaves, GetMerkleProofError, Leaf, NewRawMerkleTreeError, RawMerkleTree,
    RawMerkleTreeFromSqlError,
};

pub use tx::Tx;

pub use models::Blacklist;
pub use models::Campaign;
pub use models::Checkpoint;
pub use models::Claim;
pub use models::MerkleTree;
pub use models::NewTokenPriceMeasurement;
pub use models::NewTvlMeasurement;
pub use models::OngoingRewardAssignment;
pub use models::Pool;
pub use models::Position;
pub use models::Reward;
pub use models::Token;
pub use models::TokenPriceMeasurement;
pub use models::Transaction;
pub use models::TvlMeasurement;
pub use models::Whitelist;
pub use models::CAMPAIGNS_CHECKPOINT_ID;

#[derive(Debug)]
pub struct GenericRejection;

impl Reject for GenericRejection {}

#[derive(Clone, Debug)]
pub struct LightBlock {
    pub number: BigUint,
    pub timestamp: NaiveDateTime,
}
