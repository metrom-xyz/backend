use chrono::NaiveDateTime;
use diesel::prelude::*;

use super::{
    address::Address,
    bigint::BigInt,
    biguint::BigUint,
    db_schema::{campaigns, checkpoints, positions, rewards},
};

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, PartialEq)]
#[diesel(table_name = checkpoints)]
#[diesel(primary_key(chain_id))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Checkpoint {
    pub chain_id: BigUint,
    pub block_number: BigUint,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, PartialEq)]
#[diesel(table_name = campaigns)]
#[diesel(primary_key(chain_id, address))]
#[diesel(treat_none_as_null = true)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Campaign {
    pub chain_id: BigUint,
    pub address: Address,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub pool_address: Address,
    pub pool_tick: Option<BigInt>,
    pub update_block: Option<BigUint>,
    pub amm: Option<String>,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, AsChangeset, Debug, PartialEq)]
#[diesel(table_name = rewards)]
#[diesel(primary_key(chain_id, campaign_address))]
#[diesel(treat_none_as_null = true)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Reward {
    pub chain_id: BigUint,
    pub campaign_address: Address,
    pub token: Address,
    pub amount: BigUint,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, AsChangeset, Debug, PartialEq)]
#[diesel(table_name = positions)]
#[diesel(primary_key(chain_id, campaign_address, subgraph_id))]
#[diesel(treat_none_as_null = true)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Position {
    pub chain_id: BigUint,
    pub campaign_address: Address,
    pub subgraph_id: Vec<u8>,
    pub owner: Address,
    pub direct: bool,
    pub lower_tick: BigInt,
    pub upper_tick: BigInt,
    pub liquidity: BigUint,
    pub weight: BigUint,
    pub update_block: BigUint,
}
