mod address;
pub mod bigdecimal;
mod bigint;
mod biguint;
mod bytes;
mod bytes32;
pub mod db_schema;
mod models;
mod raw_merkle_tree;
pub mod raw_specification;
mod tx;

use chrono::NaiveDateTime;
use warp::reject::Reject;

pub use address::Address;

pub use bigint::{BigInt, BigIntFromSqlError, BI_0, BI_1};

pub use biguint::{
    BigUint, BigUintFromBigIntError, BigUintFromSqlError, BigUintToSqlError,
    NaiveDateTimeFromBigUintError, BU_0, BU_1,
};

pub use bigdecimal::{BigDecimal, BD_0, BD_1};

pub use bytes::Bytes;
pub use bytes32::{Bytes32, Bytes32FromSqlError, Bytes32FromStringError};

pub use raw_merkle_tree::{
    claims_to_leaves, GetMerkleProofError, Leaf, NewRawMerkleTreeError, RawMerkleTree,
    RawMerkleTreeFromSqlError,
};

pub use tx::Tx;

pub use models::Campaign;
pub use models::Checkpoint;
pub use models::Claim;
pub use models::MerkleTree;
pub use models::OngoingRewardAssignment;
pub use models::Pool;
pub use models::Position;
pub use models::Reward;
pub use models::Specification;
pub use models::Token;
pub use models::TokenPriceMeasurement;
pub use models::Transaction;
pub use models::TvlMeasurement;
pub use models::CAMPAIGNS_CHECKPOINT_ID;
pub use models::KPI_TRACKER_CHECKPOINT_ID;

#[derive(Debug)]
pub struct GenericRejection;

impl Reject for GenericRejection {}

#[derive(Clone, Debug)]
pub struct LightBlock {
    pub number: BigUint,
    pub timestamp: NaiveDateTime,
}
