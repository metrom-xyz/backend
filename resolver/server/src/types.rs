use std::{collections::HashMap, net::IpAddr};

use alloy::primitives::{Address, B256};
use metrom_commons::types::amm::Amm;
use serde::Deserialize;

use crate::resolvers::{
    amms::AmmResolver, liquity_v2::LiquityV2Resolver, prices::PricesResolver,
    tokens::TokensResolver,
};

#[derive(Deserialize)]
#[serde(tag = "type")]
#[serde(rename_all = "kebab-case")]
pub enum PoolAddressAlgorithm {
    // Uni v3 style (salt is keccak256(abi.encode(token0, token1, fee),
    // with fees being fixed tiers
    DeterministicFeeTiers {
        deployer: Address,
        init_code_hash: B256,
        fee_tiers: Vec<u32>,
    },
    // Algebra integral style (salt is keccak256(abi.encode(token0, token1)
    DynamicFee {
        deployer: Address,
        init_code_hash: B256,
    },
}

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
    pub fee_unit: Option<u32>,
    pub supports_get_all_pools_with_tvl: bool,
    pub pool_address_algorithm: Option<PoolAddressAlgorithm>,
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

pub struct Resolvers {
    pub tokens: TokensResolver,
    pub prices: PricesResolver,
    pub amms: AmmResolver,
    pub liquity_v2s: LiquityV2Resolver,
}

pub struct ChainCallContext {
    pub resolvers: Resolvers,
}

pub type CallContext = HashMap<i32, ChainCallContext>;
