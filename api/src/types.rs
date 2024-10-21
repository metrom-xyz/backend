use std::{collections::HashMap, net::IpAddr, sync::Arc};

use alloy::primitives::Address;
use metrom_commons::types::amm::Amm;
use metrom_resolver_client::{PoolToken, PoolWithTvl, PricedToken, ResolverClient, Token};
use serde::{Deserialize, Serialize};

use crate::{db::Db, subgraph::metrom::MetromSubgraphClient};

#[derive(Clone)]
pub struct CallContext {
    pub db: Arc<Db>,
    pub metrom_subgraph_clients: Arc<Vec<MetromSubgraphClient>>,
    pub resolver: Arc<ResolverClient>,
}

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

#[derive(Debug, Deserialize)]
pub struct ChainConfig {
    pub metrom_subgraph_url: String,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub resolver_endpoint: String,
    pub api: ApiConfig,
    pub pools_mininum_usd_tvl: f64,
    pub chains: HashMap<i32, ChainConfig>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenWithAddress {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
}

impl From<(Address, Token)> for TokenWithAddress {
    fn from((address, token): (Address, Token)) -> Self {
        TokenWithAddress {
            address,
            decimals: token.decimals,
            symbol: token.symbol,
            name: token.name,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PricedTokenWithAddress {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub usd_price: f64,
}

impl From<(Address, PricedToken)> for PricedTokenWithAddress {
    fn from((address, token): (Address, PricedToken)) -> Self {
        PricedTokenWithAddress {
            address,
            decimals: token.decimals,
            symbol: token.symbol,
            name: token.name,
            usd_price: token.usd_price,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PoolWithTvlAndAddress {
    pub address: Address,
    pub dex: String,
    pub amm: Amm,
    pub tokens: Vec<PoolToken>,
    pub usd_tvl: f64,
    pub fee: Option<f64>,
}

impl From<(Address, PoolWithTvl)> for PoolWithTvlAndAddress {
    fn from((address, pool): (Address, PoolWithTvl)) -> Self {
        PoolWithTvlAndAddress {
            address,
            dex: pool.dex,
            amm: pool.amm,
            tokens: pool.tokens,
            usd_tvl: pool.usd_tvl,
            fee: pool.fee,
        }
    }
}
