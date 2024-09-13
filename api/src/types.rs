mod config;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use diesel::prelude::Queryable;
use metrom_commons::types::raw_specification::RawSpecification;
use metrom_commons::types::Address;

pub use config::Config;
pub use config::DbConfig;
use metrom_commons::types::BigUint;
use metrom_commons::types::Bytes32;
use serde::Serialize;

use crate::db::Db;
use crate::subgraph::MetromSubgraphClient;

#[derive(Clone)]
pub struct CallContext {
    pub db: Db,
    pub metrom_subgraph_clients: Arc<HashMap<BigUint, Arc<MetromSubgraphClient>>>,
    pub stale_measurements_limit: Duration,
}

#[derive(Serialize, Clone, Debug, Queryable, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Token {
    pub address: Address,
    pub decimals: u32,
    pub symbol: String,
    pub name: String,
}

#[derive(Serialize, Clone, Debug, Queryable, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PoolInfo {
    pub address: Address,
    pub token0: Token,
    pub token1: Token,
    pub fee: f64,
    pub tvl: f64,
}

#[derive(Serialize, Clone, Debug, Queryable, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PoolInfoWithAmm {
    pub amm: String,
    pub address: Address,
    pub token0: Token,
    pub token1: Token,
    pub fee: f64,
    pub tvl: Option<f64>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RewardWithUsdPrice {
    pub address: Address,
    pub decimals: u32,
    pub symbol: String,
    pub name: String,
    pub amount: f64,
    pub usd_price: Option<f64>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CampaignInfo {
    pub chain_id: u32,
    pub id: Bytes32,
    pub from: i64,
    pub to: i64,
    pub created_at: i64,
    pub snapshotted_at: Option<i64>,
    pub pool: PoolInfoWithAmm,
    pub specification: Option<RawSpecification>,
    pub rewards: Vec<RewardWithUsdPrice>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ClaimInfo {
    pub chain_id: u32,
    pub campaign_id: Bytes32,
    pub account: Address,
    pub token: Token,
    pub amount: f64,
    pub proof: Vec<Bytes32>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PricedTokenInfo {
    pub address: Address,
    pub decimals: u32,
    pub symbol: String,
    pub name: String,
    pub price: f64,
}
