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
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub valid: bool,
    pub updated_at: Option<NaiveDateTime>,
    pub snapshotted_at: Option<NaiveDateTime>,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = pools)]
#[diesel(primary_key(campaign_chain_id, campaign_id, address))]
#[diesel(treat_none_as_null = true)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Pool {
    pub campaign_chain_id: BigUint,
    pub campaign_id: Bytes32,
    pub address: Address,
    pub amm: String,
    pub tick: Option<BigInt>,
}

pub type CampaignWithPool = (Campaign, Pool);

#[derive(Identifiable, Insertable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq)]
#[diesel(table_name = rewards)]
#[diesel(primary_key(chain_id, campaign_id, token))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Reward {
    pub chain_id: BigUint,
    pub campaign_id: Bytes32,
    pub token: Address,
    pub amount: BigUint,
}

impl Reward {
    pub fn to_owner_claim(self) -> Claim {
        Claim {
            chain_id: self.chain_id,
            campaign_id: self.campaign_id,
            account: Address::zero(),
            token: self.token,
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
        return !self.liquidity.is_zero() && self.lower_tick.le(tick) && self.upper_tick.ge(tick);
    }
}

#[derive(Insertable, Identifiable, Queryable, Selectable, AsChangeset, Debug, Clone, PartialEq)]
#[diesel(table_name = ongoing_reward_assignments)]
#[diesel(primary_key(chain_id, campaign_id, account, token))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct OngoingRewardAssignment {
    pub chain_id: BigUint,
    pub campaign_id: Bytes32,
    pub account: Address,
    pub token: Address,
    pub amount: BigUint,
}

impl OngoingRewardAssignment {
    pub fn to_claim(self) -> Claim {
        Claim {
            chain_id: self.chain_id,
            campaign_id: self.campaign_id,
            account: self.account,
            token: self.token,
            amount: self.amount,
        }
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

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = whitelisted_accounts)]
#[diesel(primary_key(chain_id, campaign_id, address))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct WhitelistedAccount {
    pub chain_id: BigUint,
    pub campaign_id: Bytes32,
    pub address: Address,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = blacklisted_accounts)]
#[diesel(primary_key(chain_id, campaign_id, address))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct BlacklistedAccount {
    pub chain_id: BigUint,
    pub campaign_id: Bytes32,
    pub address: Address,
}
