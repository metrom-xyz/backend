use std::{collections::HashMap, net::IpAddr};

use chrono::NaiveDateTime;
use diesel::prelude::*;
use metrom_commons::types::{Address, BigDecimal, BigUint};
use serde::Deserialize;

use crate::db_schema::tvl_measurements;

#[derive(Debug, Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ApiConfig {
    pub host: IpAddr,
    pub port: u16,
}

pub type BaseTokens = HashMap<String, Address>;

#[derive(Debug, Deserialize, Clone)]
pub struct ChainConfig {
    pub id: BigUint,
    pub amm_subgraphs: Vec<String>,
    pub base_tokens: BaseTokens,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub api: ApiConfig,
    pub measurements_schedule: String,
    pub chains: Vec<ChainConfig>,
}

#[derive(Insertable, Queryable, Selectable, Debug, Clone, PartialEq)]
#[diesel(table_name = tvl_measurements)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct InsertableTvlMeasurement {
    pub chain_id: BigUint,
    pub pool_address: Address,
    pub created_at: NaiveDateTime,
    pub tvl: BigDecimal,
}
