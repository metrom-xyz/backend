use std::sync::LazyLock;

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

pub static CAMPAIGNS_CHECKPOINT_ID: LazyLock<BigUint> =
    LazyLock::new(|| "1".parse::<BigUint>().unwrap());
pub static KPI_TRACKER_CHECKPOINT_ID: LazyLock<BigUint> =
    LazyLock::new(|| "2".parse::<BigUint>().unwrap());

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = checkpoints)]
#[diesel(primary_key(chain_id, id))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Checkpoint {
    pub chain_id: BigUint,
    pub id: BigUint,
    pub block_number: BigUint,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq, Serialize)]
#[diesel(table_name = tokens)]
#[diesel(primary_key(chain_id, address))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Token {
    pub chain_id: BigUint,
    pub address: Address,
    pub decimals: BigUint,
    pub symbol: String,
    pub name: String,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = pools)]
#[diesel(primary_key(chain_id, address))]
#[diesel(treat_none_as_null = true)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Pool {
    pub chain_id: BigUint,
    pub address: Address,
    pub amm: String,
    pub token0_address: Address,
    pub token1_address: Address,
    pub fee: BigDecimal,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = campaigns)]
#[diesel(primary_key(chain_id, id))]
#[diesel(treat_none_as_null = true)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Campaign {
    pub chain_id: BigUint,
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
#[diesel(primary_key(chain_id, campaign_id, token_address))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Reward {
    pub chain_id: BigUint,
    pub campaign_id: Bytes32,
    pub token_address: Address,
    pub amount: BigUint,
}

#[allow(clippy::from_over_into)]
impl Into<Claim> for Reward {
    fn into(self) -> Claim {
        Claim {
            chain_id: self.chain_id,
            campaign_id: self.campaign_id,
            account: Address::zero(),
            token_address: self.token_address,
            amount: self.amount,
        }
    }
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
}

impl Position {
    pub fn is_active(&self, tick: &BigInt) -> bool {
        !self.liquidity.is_zero() && self.lower_tick.le(tick) && self.upper_tick.ge(tick)
    }
}

#[derive(Insertable, Identifiable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq)]
#[diesel(table_name = ongoing_reward_assignments)]
#[diesel(primary_key(chain_id, campaign_id, account, token_address))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct OngoingRewardAssignment {
    pub chain_id: BigUint,
    pub campaign_id: Bytes32,
    pub account: Address,
    pub token_address: Address,
    pub amount: BigUint,
}

#[allow(clippy::from_over_into)]
impl Into<Claim> for OngoingRewardAssignment {
    fn into(self) -> Claim {
        Claim {
            chain_id: self.chain_id,
            campaign_id: self.campaign_id,
            account: self.account,
            token_address: self.token_address,
            amount: self.amount,
        }
    }
}

#[derive(Insertable, Identifiable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq)]
#[diesel(table_name = claims)]
#[diesel(primary_key(chain_id, campaign_id, account, token_address))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Claim {
    pub chain_id: BigUint,
    pub campaign_id: Bytes32,
    pub account: Address,
    pub token_address: Address,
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

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = whitelists)]
#[diesel(primary_key(chain_id, campaign_id))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Whitelist {
    pub chain_id: BigUint,
    pub campaign_id: Bytes32,
    pub list: Vec<Address>,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = blacklists)]
#[diesel(primary_key(chain_id, campaign_id))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Blacklist {
    pub chain_id: BigUint,
    pub campaign_id: Bytes32,
    pub list: Vec<Address>,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = transactions)]
#[diesel(primary_key(chain_id, hash))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Transaction {
    pub chain_id: BigUint,
    pub hash: Bytes32,
    pub nonce: i32,
    pub body: Tx,
    pub broadcasted_at: NaiveDateTime,
}

#[derive(Insertable, Identifiable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = tvl_measurements)]
#[diesel(primary_key(chain_id, pool_address, block_number, block_timestamp))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct TvlMeasurement {
    pub chain_id: BigUint,
    pub pool_address: Address,
    pub block_number: BigUint,
    pub block_timestamp: NaiveDateTime,
    pub tvl: BigDecimal,
}

#[derive(Insertable, Identifiable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = token_price_measurements)]
#[diesel(primary_key(chain_id, token_address, block_number, block_timestamp))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct TokenPriceMeasurement {
    pub chain_id: BigUint,
    pub token_address: Address,
    pub block_number: BigUint,
    pub block_timestamp: NaiveDateTime,
    pub price: BigDecimal,
}
