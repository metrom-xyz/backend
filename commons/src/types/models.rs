use chrono::NaiveDateTime;
use diesel::prelude::*;
use num_traits::CheckedSub;
use thiserror::Error;

use super::{
    address::Address,
    bigint::BigInt,
    biguint::BigUint,
    bytes::Bytes,
    bytes32::Bytes32,
    db_schema::{campaigns, checkpoints, claims, merkle_trees, positions, rewards},
    raw_merkle_tree::RawMerkleTree,
};

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = checkpoints)]
#[diesel(primary_key(chain_id))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Checkpoint {
    pub chain_id: BigUint,
    pub block_number: BigUint,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = campaigns)]
#[diesel(primary_key(chain_id, id))]
#[diesel(treat_none_as_null = true)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Campaign {
    pub chain_id: BigUint,
    pub id: Bytes32,
    pub target_chain_id: BigUint,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub pool_address: Address,
    pub pool_tick: Option<BigInt>,
    pub update_block_number: Option<BigUint>,
    pub update_block_timestamp: Option<NaiveDateTime>,
    pub snapshot_block_timestamp: Option<NaiveDateTime>,
    pub amm: Option<String>,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq)]
#[diesel(table_name = rewards)]
#[diesel(primary_key(chain_id, campaign_id))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Reward {
    pub chain_id: BigUint,
    pub campaign_id: Bytes32,
    pub token: Address,
    pub amount: BigUint,
}

#[derive(Error, Debug)]
pub enum UpdatePositionWeightError {
    #[error("Negative update block range")]
    NegativeUpdateBlocksRange,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq)]
#[diesel(table_name = positions)]
#[diesel(primary_key(chain_id, campaign_id, id))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Position {
    pub chain_id: BigUint,
    pub campaign_id: Bytes32,
    pub id: Bytes,
    pub owner: Address,
    pub direct: bool,
    pub lower_tick: BigInt,
    pub upper_tick: BigInt,
    pub liquidity: BigUint,
    pub weight: BigUint,
    pub update_block: BigUint,
}

impl Position {
    pub fn is_in_range(&self, tick: &BigInt) -> bool {
        return self.lower_tick.le(tick) && self.upper_tick.ge(tick);
    }

    pub fn update_weight(
        &mut self,
        block_number: &BigUint,
    ) -> Result<(), UpdatePositionWeightError> {
        let blocks_since_last_update = block_number
            .checked_sub(&self.update_block)
            .ok_or(UpdatePositionWeightError::NegativeUpdateBlocksRange)?;
        self.weight += self.liquidity.clone() * BigUint(blocks_since_last_update);
        self.update_block = block_number.clone();
        Ok(())
    }
}

#[derive(Insertable, Identifiable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq)]
#[diesel(table_name = claims)]
#[diesel(primary_key(chain_id, campaign_id, account, token))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Claim {
    pub chain_id: BigUint,
    pub campaign_id: Bytes32,
    pub account: Address,
    pub token: Address,
    pub amount: BigUint,
}

#[derive(Insertable, Identifiable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq)]
#[diesel(table_name = merkle_trees)]
#[diesel(primary_key(chain_id, campaign_id))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct MerkleTree {
    pub chain_id: BigUint,
    pub campaign_id: Bytes32,
    pub data: RawMerkleTree,
}
