mod config;

use std::collections::HashMap;
use std::sync::Arc;

use metrom_commons::types::{Address, BigUint};

pub use config::Config;
pub use config::DbConfig;
use serde::Serialize;

use crate::db::Db;
use crate::pool_info_provider::PoolInfoProvider;
use crate::subgraph::MetromSubgraphClient;
use crate::token_prices_provider::TokenPricesProvider;

#[derive(Clone)]
pub struct ChainContext {
    pub id: BigUint,
    pub name: String,
}

#[derive(Clone)]
pub struct CallContext {
    pub chain: ChainContext,
    pub db: Db,
    pub metrom_subgraph_client: Arc<MetromSubgraphClient>,
    pub pool_info_provider: PoolInfoProvider,
    pub token_prices_provider: TokenPricesProvider,
    pub token_defillama_ids: HashMap<Address, String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Token {
    pub address: Address,
    pub symbol: String,
    pub name: String,
    pub decimals: u32,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PoolInfo {
    pub address: Address,
    pub amm: String,
    pub token0: Token,
    pub token1: Token,
}
