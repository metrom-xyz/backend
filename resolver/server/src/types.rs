use std::{collections::HashMap, net::IpAddr};

use alloy::primitives::Address;
use metrom_commons::types::amm::Amm;
use serde::Deserialize;

use crate::resolvers::{
    amms::{pools::AmmPoolsResolver, tvls::AmmPoolTvlsResolver},
    liquity_v2::{collaterals::LiquityV2CollateralsResolver, debt::LiquityV2DebtResolver},
    prices::PricesResolver,
    tokens::TokensResolver,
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
    pub minimum_base_token_usd_liquidity: f64,
}

#[derive(Deserialize)]
pub struct CachingConfig {
    pub pricing_cache_duration_seconds: u64,
    pub liquity_v2_collaterals_cache_duration_seconds: u64,
}

#[derive(Deserialize)]
pub struct AmmConfig {
    pub amm: Amm,
    pub subgraph_url: String,
    pub fee_unit: Option<f64>,
    pub supports_get_all_pools_with_tvl: bool,
}

#[derive(Deserialize)]
pub struct ChainConfig {
    pub rpc_url: String,
    pub multicall3_address: Address,
    pub dexes: HashMap<String, Vec<AmmConfig>>,
    pub liquity_v2s: HashMap<String, String>,
    pub base_tokens: HashMap<Address, String>,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub api: ApiConfig,
    pub pricing: PricingConfig,
    pub caching: CachingConfig,
    pub chains: HashMap<i32, ChainConfig>,
}

pub struct AmmResolvers {
    pub pools: AmmPoolsResolver,
    pub tvls: AmmPoolTvlsResolver,
}

pub struct LiquityV2Resolvers {
    pub debts: LiquityV2DebtResolver,
    pub collaterals: LiquityV2CollateralsResolver,
}

pub struct Resolvers {
    pub tokens: TokensResolver,
    pub prices: PricesResolver,
    pub amms: AmmResolvers,
    pub liquity_v2s: LiquityV2Resolvers,
}

pub struct ChainCallContext {
    pub resolvers: Resolvers,
}

pub type CallContext = HashMap<i32, ChainCallContext>;
