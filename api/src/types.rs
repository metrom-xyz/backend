mod config;

use std::sync::Arc;
use std::time::Duration;

use diesel::prelude::Queryable;
use metrom_commons::types::Address;

pub use config::Config;
pub use config::DbConfig;
use metrom_commons::types::{BigDecimal, BigUint, Bytes32, Token};
use serde::Serialize;

use crate::db::Db;
use crate::subgraph::MetromSubgraphClient;

#[derive(Clone)]
pub struct CallContext {
    pub db: Db,
    pub metrom_subgraph_client: Arc<MetromSubgraphClient>,
    pub stale_measurements_limit: Duration,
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
    pub fee: BigUint,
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

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CampaignInfo {
    pub id: Bytes32,
    pub from: i64,
    pub to: i64,
    pub created_at: i64,
    pub snapshotted_at: Option<i64>,
    pub pool: PoolInfoWithAmm,
    pub whitelist: Option<Vec<Address>>,
    pub blacklist: Option<Vec<Address>>,
    pub rewards: Vec<RewardWithUsdPrice>,
}
