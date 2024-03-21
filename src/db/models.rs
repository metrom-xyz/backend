use std::time::SystemTime;

use bigdecimal::BigDecimal;
use diesel::prelude::*;

use crate::db::schema::{campaigns, checkpoints, pool_states, position_states};

use super::{DbAddress, DbTxHash};

#[derive(Insertable, Queryable, Selectable, Debug, PartialEq)]
#[diesel(table_name = checkpoints)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Checkpoint {
    pub chain_id: BigDecimal,
    pub block_number: BigDecimal,
}

#[derive(Insertable, Queryable, Selectable, Debug, PartialEq)]
#[diesel(table_name = campaigns)]
#[diesel(treat_none_as_null = true)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Campaign {
    pub chain_id: BigDecimal,
    pub address: DbAddress,
    pub from: SystemTime,
    pub to: SystemTime,
    pub creation_block: BigDecimal,
    pub update_block: Option<BigDecimal>,
    pub amm: Option<String>,
    pub epoch_tx_hash: Option<DbTxHash>,
}

#[derive(Insertable, Queryable, Selectable, Debug, PartialEq)]
#[diesel(table_name = pool_states)]
#[diesel(treat_none_as_null = true)]
#[diesel(check_for_backend(diesel::pg::Pg))]
#[diesel(belongs_to(Campaign))]
pub struct PoolState {
    pub chain_id: BigDecimal,
    pub campaign_address: DbAddress,
    pub address: DbAddress,
    pub tick: BigDecimal,
}

#[derive(Insertable, Queryable, Selectable, Debug, PartialEq)]
#[diesel(table_name = position_states)]
#[diesel(treat_none_as_null = true)]
#[diesel(check_for_backend(diesel::pg::Pg))]
#[diesel(belongs_to(Campaign))]
pub struct PositionState {
    pub chain_id: BigDecimal,
    pub campaign_address: DbAddress,
    pub owner: DbAddress,
    pub direct: bool,
    pub lower_tick: BigDecimal,
    pub upper_tick: BigDecimal,
    pub liquidity: BigDecimal,
    pub weight: BigDecimal,
}
