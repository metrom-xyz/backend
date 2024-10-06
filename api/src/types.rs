mod config;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use diesel::prelude::Queryable;
use metrom_commons::types::raw_specification::RawSpecification;
use metrom_commons::types::Address;

pub use config::Config;
pub use config::DbConfig;
use metrom_commons::types::BigDecimal;
use metrom_commons::types::BigUint;
use metrom_commons::types::Bytes32;
use serde::Deserialize;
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
    pub decimals: BigUint,
    pub symbol: String,
    pub name: String,
}

#[derive(Serialize, Clone, Debug, Queryable, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PoolInfo {
    pub address: Address,
    pub token0: Token,
    pub token1: Token,
    pub fee: BigDecimal,
    pub tvl: BigDecimal,
}

#[derive(Serialize, Clone, Debug, Queryable, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PoolInfoWithAmm {
    pub amm: String,
    pub address: Address,
    pub token0: Token,
    pub token1: Token,
    pub fee: BigDecimal,
    pub tvl: Option<BigDecimal>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RewardWithUsdPrice {
    pub address: Address,
    pub decimals: BigUint,
    pub symbol: String,
    pub name: String,
    pub amount: BigUint,
    pub usd_price: Option<BigDecimal>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub enum CampaignStatus {
    Upcoming,
    Active,
    Expired,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CampaignInfo {
    pub chain_id: BigUint,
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
    pub chain_id: BigUint,
    pub campaign_id: Bytes32,
    pub token: Token,
    pub amount: BigUint,
    pub proof: Vec<Bytes32>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PricedTokenInfo {
    pub address: Address,
    pub decimals: BigUint,
    pub symbol: String,
    pub name: String,
    pub price: BigDecimal,
}
