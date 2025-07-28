use std::{collections::HashMap, net::IpAddr};

use anyhow::Context;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::{
    address::Address, amm::Amm, amm_pool_id_algorithm::AmmPoolIdAlgorithm, chain_type::ChainType,
};
use metrom_resolver_commons::ByChainTypeAndId;
use serde::Deserialize;

use crate::resolvers::{
    amms::AmmResolver, gmx_v1::GmxV1Resolver, liquity_v2::LiquityV2Resolver, prices::PricesResolver,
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
    pub liquidities_by_addresses_cache_duration_seconds: u64,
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
    pub r#type: ChainType,
    pub pricing: PricingConfig,
    pub chain_adapter_url: String,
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
    pub prices: PricesResolver,
    pub amms: AmmResolver,
    pub liquity_v2s: LiquityV2Resolver,
    pub gmx_v1s: GmxV1Resolver,
}

pub struct ChainCallContext {
    pub chain_adapter_client: ChainAdapterClient,
    pub resolvers: Resolvers,
}

pub struct CallContext(ByChainTypeAndId<ChainCallContext>);

impl CallContext {
    pub fn new(context: ByChainTypeAndId<ChainCallContext>) -> Self {
        Self(context)
    }

    pub fn by_chain_type_and_id(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> anyhow::Result<&ChainCallContext> {
        self.0
            .get(&chain_type)
            .with_context(|| format!("No call context available for chain type {chain_type}"))?
            .get(&chain_id)
            .with_context(|| {
                format!(
                    "No call context available for chain type {chain_type} and chain id {chain_id}"
                )
            })
    }
}
