use std::{collections::HashMap, net::IpAddr, sync::Arc};

use alloy::primitives::Address;
use serde::Deserialize;

use crate::{
    resolvers::{
        pools::PoolsResolver, prices::PricesResolver, tokens::TokensResolver, tvls::TvlsResolver,
    },
    subgraphs::amm::AmmSubgraphClient,
};

#[derive(Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Deserialize)]
pub struct ApiConfig {
    pub host: IpAddr,
    pub port: u16,
}

#[derive(Deserialize)]
pub struct PricingConfig {
    pub cache_duration_seconds: u64,
    pub minimum_base_token_usd_liquidity: f64,
}

#[derive(Deserialize)]
pub struct AmmConfig {
    pub subgraph_url: String,
    pub fee_unit: Option<f64>,
}

#[derive(Deserialize)]
pub struct ChainConfig {
    pub rpc_url: String,
    pub multicall3_address: Address,
    pub amms: HashMap<String, AmmConfig>,
    pub base_tokens: HashMap<Address, String>,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub api: ApiConfig,
    pub pricing: PricingConfig,
    pub chains: HashMap<i32, ChainConfig>,
}

pub struct Resolvers {
    pub tokens: TokensResolver,
    pub pools: PoolsResolver,
    pub prices: PricesResolver,
    pub tvls: TvlsResolver,
}

pub struct ChainCallContext {
    pub resolvers: Resolvers,
    pub amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
}

pub type CallContext = HashMap<i32, ChainCallContext>;
