use chrono::NaiveDateTime;
use diesel::prelude::*;
use serde::Serialize;

use super::{
    super::traits::Zero,
    address::Address,
    bigdecimal::BigDecimal,
    bigint::BigInt,
    biguint::BigUint,
    bytes::Bytes,
    bytes32::Bytes32,
    db_schema::{
        blacklists, campaigns, checkpoints, claims, merkle_trees, ongoing_reward_assignments,
        pools, positions, rewards, token_price_measurements, tokens, transactions,
        tvl_measurements, whitelists,
    },
    raw_merkle_tree::RawMerkleTree,
    tx::Tx,
};

pub const CAMPAIGNS_CHECKPOINT_ID: i32 = 0;

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = checkpoints)]
#[diesel(primary_key(id))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Checkpoint {
    pub id: i32,
    pub block_number: BigUint,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq, Serialize)]
#[diesel(table_name = tokens)]
#[diesel(primary_key(address))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Token {
    pub address: Address,
    pub decimals: BigUint,
    pub symbol: String,
    pub name: String,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = pools)]
#[diesel(primary_key(address))]
#[diesel(treat_none_as_null = true)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Pool {
    pub address: Address,
    pub amm: String,
    pub token0_address: Address,
    pub token1_address: Address,
    pub fee: BigUint,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = campaigns)]
#[diesel(primary_key(id))]
#[diesel(treat_none_as_null = true)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Campaign {
    pub id: Bytes32,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub pool_address: Address,
    pub tick: Option<BigInt>,
    pub valid: bool,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub snapshotted_at: Option<NaiveDateTime>,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq)]
#[diesel(table_name = rewards)]
#[diesel(primary_key(campaign_id, token))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Reward {
    pub campaign_id: Bytes32,
    pub token: Address,
    pub amount: BigUint,
}

#[allow(clippy::from_over_into)]
impl Into<Claim> for Reward {
    fn into(self) -> Claim {
        Claim {
            campaign_id: self.campaign_id,
            account: Address::zero(),
            token: self.token,
            amount: self.amount,
        }
    }
}

#[derive(Identifiable, Insertable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq)]
#[diesel(table_name = positions)]
#[diesel(primary_key(campaign_id, id))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Position {
    pub campaign_id: Bytes32,
    pub id: Bytes,
    pub owner: Address,
    pub direct: bool,
    pub lower_tick: BigInt,
    pub upper_tick: BigInt,
    pub liquidity: BigUint,
}

impl Position {
    pub fn is_active(&self, tick: &BigInt) -> bool {
        !self.liquidity.is_zero() && self.lower_tick.le(tick) && self.upper_tick.ge(tick)
    }
}

#[derive(Insertable, Identifiable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq)]
#[diesel(table_name = ongoing_reward_assignments)]
#[diesel(primary_key(campaign_id, account, token))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct OngoingRewardAssignment {
    pub campaign_id: Bytes32,
    pub account: Address,
    pub token: Address,
    pub amount: BigUint,
}

#[allow(clippy::from_over_into)]
impl Into<Claim> for OngoingRewardAssignment {
    fn into(self) -> Claim {
        Claim {
            campaign_id: self.campaign_id,
            account: self.account,
            token: self.token,
            amount: self.amount,
        }
    }
}

#[derive(Insertable, Identifiable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq)]
#[diesel(table_name = claims)]
#[diesel(primary_key(campaign_id, account, token))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Claim {
    pub campaign_id: Bytes32,
    pub account: Address,
    pub token: Address,
    pub amount: BigUint,
}

#[derive(Insertable, Identifiable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq)]
#[diesel(table_name = merkle_trees)]
#[diesel(primary_key(campaign_id))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct MerkleTree {
    pub campaign_id: Bytes32,
    pub data: RawMerkleTree,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = whitelists)]
#[diesel(primary_key(campaign_id))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Whitelist {
    pub campaign_id: Bytes32,
    pub list: Vec<Address>,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = blacklists)]
#[diesel(primary_key(campaign_id))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Blacklist {
    pub campaign_id: Bytes32,
    pub list: Vec<Address>,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = transactions)]
#[diesel(primary_key(hash))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Transaction {
    pub hash: Bytes32,
    pub nonce: i32,
    pub body: Tx,
    pub broadcasted_at: NaiveDateTime,
}

#[derive(Identifiable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = tvl_measurements)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct TvlMeasurement {
    pub id: i32,
    pub pool_address: Address,
    pub measured_at: NaiveDateTime,
    pub tvl: BigDecimal,
}

#[derive(Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = tvl_measurements)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct NewTvlMeasurement {
    pub pool_address: Address,
    pub measured_at: NaiveDateTime,
    pub tvl: BigDecimal,
}

#[derive(Identifiable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = token_price_measurements)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct TokenPriceMeasurement {
    pub id: i32,
    pub token_address: Address,
    pub measured_at: NaiveDateTime,
    pub price: BigDecimal,
}

#[derive(Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = token_price_measurements)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct NewTokenPriceMeasurement {
    pub token_address: Address,
    pub measured_at: NaiveDateTime,
    pub price: BigDecimal,
}
