use chrono::NaiveDateTime;
use diesel::prelude::*;

use crate::db::{
    self,
    schema::{campaigns, checkpoints, positions, rewards},
};

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, PartialEq)]
#[diesel(table_name = checkpoints)]
#[diesel(primary_key(chain_id))]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Checkpoint {
    pub chain_id: db::BigUint,
    pub block_number: db::BigUint,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, Debug, PartialEq)]
#[diesel(table_name = campaigns)]
#[diesel(primary_key(chain_id, address))]
#[diesel(treat_none_as_null = true)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Campaign {
    pub chain_id: db::BigUint,
    pub address: db::Address,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub pool_address: db::Address,
    pub pool_tick: Option<db::BigInt>,
    pub update_block: Option<db::BigUint>,
    pub amm: Option<String>,
    pub epoch_tx_hash: Option<db::Bytes32>,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, AsChangeset, Debug, PartialEq)]
#[diesel(table_name = rewards)]
#[diesel(primary_key(chain_id, campaign_address))]
#[diesel(treat_none_as_null = true)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Reward {
    pub chain_id: db::BigUint,
    pub campaign_address: db::Address,
    pub token: db::Address,
    pub amount: db::BigUint,
}

#[derive(Identifiable, Insertable, Queryable, Selectable, AsChangeset, Debug, PartialEq)]
#[diesel(table_name = positions)]
#[diesel(primary_key(chain_id, campaign_address, subgraph_id))]
#[diesel(treat_none_as_null = true)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Position {
    pub chain_id: db::BigUint,
    pub campaign_address: db::Address,
    pub subgraph_id: Vec<u8>,
    pub owner: db::Address,
    pub direct: bool,
    pub lower_tick: db::BigInt,
    pub upper_tick: db::BigInt,
    pub liquidity: db::BigUint,
    pub weight: db::BigUint,
    pub update_block: db::BigUint,
}
