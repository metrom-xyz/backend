use chrono::NaiveDateTime;
use diesel::prelude::*;

use super::{
    super::traits::Zero,
    address::Address,
    bigint::BigInt,
    biguint::BigUint,
    bytes::Bytes,
    bytes32::Bytes32,
    db_schema::{
        blacklisted_accounts, campaigns, checkpoints, claims, merkle_trees,
        ongoing_reward_assignments, pools, positions, rewards, whitelisted_accounts,
    },
    raw_merkle_tree::RawMerkleTree,
};

pub const CHECKPOINT_ID: i32 = 1;

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = checkpoints)]
#[diesel(primary_key(id))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Checkpoint {
    pub id: i32,
    pub block_number: BigUint,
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
    pub valid: bool,
    pub updated_at: Option<NaiveDateTime>,
    pub snapshotted_at: Option<NaiveDateTime>,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = pools)]
#[diesel(primary_key(campaign_id, address))]
#[diesel(treat_none_as_null = true)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Pool {
    pub campaign_id: Bytes32,
    pub address: Address,
    pub amm: String,
    pub tick: Option<BigInt>,
}

pub type CampaignWithPool = (Campaign, Pool);

#[derive(Identifiable, Insertable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq)]
#[diesel(table_name = rewards)]
#[diesel(primary_key(campaign_id, token))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Reward {
    pub campaign_id: Bytes32,
    pub token: Address,
    pub amount: BigUint,
}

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
        return !self.liquidity.is_zero() && self.lower_tick.le(tick) && self.upper_tick.ge(tick);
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
#[diesel(table_name = whitelisted_accounts)]
#[diesel(primary_key(campaign_id, address))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct WhitelistedAccount {
    pub campaign_id: Bytes32,
    pub address: Address,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = blacklisted_accounts)]
#[diesel(primary_key(campaign_id, address))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct BlacklistedAccount {
    pub campaign_id: Bytes32,
    pub address: Address,
}
