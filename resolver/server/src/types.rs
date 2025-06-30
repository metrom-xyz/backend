use std::{collections::HashMap, net::IpAddr};

use alloy::primitives::Address;
use metrom_commons::types::{amm::Amm, amm_pool_id_algorithm::AmmPoolIdAlgorithm};
use serde::Deserialize;

use crate::resolvers::{
    amms::AmmResolver, blocks::BlocksResolver, gmx_v1::GmxV1Resolver,
    liquity_v2::LiquityV2Resolver, prices::PricesResolver, tokens::TokensResolver,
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
    pub tvl_cache_duration_seconds: u64,
    pub liquidity_cache_duration_seconds: u64,
    pub liquity_v2_collaterals_cache_duration_seconds: u64,
    pub gmx_v1_collaterals_cache_duration_seconds: u64,
    pub blocks_at_timestamp_cache_duration_seconds: u64,
    pub liquidities_by_addresses_cache_duration_seconds: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "type")]
pub enum BlocksResolverConfig {
    Rpc {
        latest_safe_block_offset: u64,
        max_batch_call_size: u64,
    },
    Subgraph {
        subgraph_url: String,
        latest_safe_block_offset: u64,
    },
}

#[derive(Deserialize)]
pub struct AmmConfig {
    pub amm: Amm,
    pub subgraph_url: String,
    pub fee_unit: Option<u32>,
    pub supports_get_all_pools_with_tvl: bool,
    pub pool_id_algorithm: Option<AmmPoolIdAlgorithm>,
}

#[derive(Deserialize)]
pub struct ChainConfig {
    pub pricing: PricingConfig,
    pub rpc_url: String,
    pub multicall3_address: Address,
    pub blocks_resolver: BlocksResolverConfig,
    pub dexes: HashMap<String, Vec<AmmConfig>>,
    pub liquity_v2s: HashMap<String, String>,
    pub gmx_v1s: HashMap<String, String>,
    pub base_tokens: HashMap<Address, String>,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub api: ApiConfig,
    pub caching: CachingConfig,
    pub chains: HashMap<i32, ChainConfig>,
}

pub struct Resolvers {
    pub tokens: TokensResolver,
    pub prices: PricesResolver,
    pub amms: AmmResolver,
    pub liquity_v2s: LiquityV2Resolver,
    pub gmx_v1s: GmxV1Resolver,
    pub blocks: BlocksResolver,
}

pub struct ChainCallContext {
    pub resolvers: Resolvers,
}

pub type CallContext = HashMap<i32, ChainCallContext>;
