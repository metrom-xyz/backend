use std::{collections::HashMap, net::IpAddr, sync::Arc};

use anyhow::Context;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::{ByChainTypeAndId, address::Address, chain_type::ChainType};
use metrom_data_sources::registry::{
    DataSourceConfig, DexDataSourceConfig, FungibleAssetsDataSourceConfig,
};
use serde::Deserialize;

use crate::resolvers::{
    aave_v3::AaveV3Resolver, addresses::AddressesResolver, amms::AmmResolver,
    apr_data::AprDataResolver, coingecko::CoingeckoResolver, covalent::CovalentResolver,
    defillama::DefiLlamaResolver, erc4626::Erc4626Resolver,
    fungible_assets::FungibleAssetsResolver, gmx_v1::GmxV1Resolver, liquity_v2::LiquityV2Resolver,
    metrom::MetromResolver, odyssey::OdysseyResolver, prices::PricesResolver,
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
    pub pricing_cache_ttl: u64,
    pub tvl_cache_ttl: u64,
    pub liquidity_cache_ttl: u64,
    pub liquity_v2_collaterals_cache_ttl: u64,
    pub gmx_v1_collaterals_cache_ttl: u64,
    pub aave_v3_collaterals_cache_ttl: u64,
    pub aave_v3_usd_net_supplies_cache_ttl: u64,
    pub token_total_supply_cache_ttl: u64,
    pub tokens_cache_ttl: u64,
    pub non_lp_negative_cache_ttl: u64,
    pub odyssey_strategy_assets_cache_ttl: u64,
    pub erc4626_vaults_cache_ttl: u64,
    pub fungible_asset_support_cache_ttl: u64,
    pub eoa_classification_cache_ttl: u64,
    pub campaign_ids_by_owner_cache_ttl: u64,
    pub whitelisted_tokens_cache_ttl: u64,
    pub claim_accounts_cache_ttl: u64,
    pub activities_cache_ttl: u64,
    pub data_hashes_cache_ttl: u64,
}

#[derive(Deserialize)]
pub struct DataSourcesConfig {
    pub metrom: Option<DataSourceConfig>,
    pub dexes: HashMap<String, DexDataSourceConfig>,
    pub liquity_v2s: HashMap<String, DataSourceConfig>,
    pub gmx_v1s: HashMap<String, DataSourceConfig>,
    pub aave_v3s: HashMap<String, DataSourceConfig>,
    pub fungible_assets: Option<FungibleAssetsDataSourceConfig>,
    pub multisigs: Option<Vec<DataSourceConfig>>,
    pub odysseys: HashMap<String, DataSourceConfig>,
    pub erc4626s: HashMap<String, DataSourceConfig>,
}

#[derive(Deserialize)]
pub struct ChainConfig {
    pub defillama_id: Option<String>,
    pub coingecko_id: Option<String>,
    pub geckoterminal_id: Option<String>,
    pub covalent_id: Option<String>,
    pub pricing: PricingConfig,
    pub data_sources: DataSourcesConfig,
    pub base_tokens: HashMap<Address, String>,
}

#[derive(Deserialize)]
pub struct ChainTypeConfig {
    pub chain_adapter_url: String,
    pub configs: HashMap<i32, ChainConfig>,
}

#[derive(Deserialize)]
pub struct CronConfig {
    pub dexes_refresh_schedule: String,
}

#[derive(Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub api: ApiConfig,
    pub caching: CachingConfig,
    pub cron: CronConfig,
    pub coingecko_api_key: String,
    pub covalent_api_key: String,
    pub chains: HashMap<ChainType, ChainTypeConfig>,
}

pub struct Resolvers {
    pub prices: PricesResolver,
    pub amm: AmmResolver,
    pub liquity_v2: LiquityV2Resolver,
    pub gmx_v1: GmxV1Resolver,
    pub aave_v3: AaveV3Resolver,
    pub tokens: TokensResolver,
    pub addresses: AddressesResolver,
    pub odyssey: OdysseyResolver,
    pub apr_data: AprDataResolver,
    pub erc4626: Erc4626Resolver,
    pub fungible_assets: Option<FungibleAssetsResolver>,
    pub metrom: Option<MetromResolver>,
}

pub struct ChainCallContext {
    pub chain_adapter_client: ChainAdapterClient,
    pub resolvers: Resolvers,
}

pub struct CallContext {
    pub coingecko_resolver: Arc<CoingeckoResolver>,
    pub defillama_resolver: DefiLlamaResolver,
    pub covalent_resolver: CovalentResolver,
    chain_contexts: ByChainTypeAndId<ChainCallContext>,
}

impl CallContext {
    pub fn new(
        coingecko_resolver: Arc<CoingeckoResolver>,
        defillama_resolver: DefiLlamaResolver,
        covalent_resolver: CovalentResolver,
        chain_contexts: ByChainTypeAndId<ChainCallContext>,
    ) -> Self {
        Self {
            coingecko_resolver,
            defillama_resolver,
            covalent_resolver,
            chain_contexts,
        }
    }

    pub fn by_chain_type_and_id(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> anyhow::Result<&ChainCallContext> {
        self.chain_contexts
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
