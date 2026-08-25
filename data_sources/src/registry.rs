use std::{collections::HashMap, fmt::Display, sync::Arc, sync::LazyLock};

use metrom_commons::{
    db::DbConnectError,
    types::{
        ByChainTypeAndId, address::Address, alm::Alm, amm_pool_id::AmmPoolId, chain_type::ChainType,
    },
};
use serde::Deserialize;
use thiserror::Error;

use crate::{
    aptos_indexer::{
        aave_v3::AaveV3AptosIndexerClient,
        goblin::GoblinAptosIndexerClient,
        hyperion::{HyperionAptosIndexerClient, HyperionPriceableAptosIndexerClient},
        layer_zero::LayerZeroAptosIndexerClient,
        metrom::MetromAptosIndexerClient,
        thala::{ThalaAptosIndexerClient, ThalaPriceableAptosIndexerClient},
    },
    clients::gql::GqlClientError,
    covalent::CovalentApiClient,
    gql::{
        aave_v3::AaveV3SubgraphClient,
        alms::{ichi::IchiSubgraphClient, steer::SteerSubgraphClient},
        amms::{
            algebra_integral::{
                AlgebraIntegralPriceableSubgraphClient, AlgebraIntegralSubgraphClient,
            },
            balancer_v3::{
                BalancerV3BaseTokenSubgraphClient, BalancerV3GaugesSubgraphClient,
                BalancerV3SubgraphClient,
            },
            carbon::{CarbonBaseTokenSubgraphClient, CarbonSubgraphClient},
            croc::{CrocPriceableSubgraphClient, CrocSubgraphClient},
            curve::CurveBaseTokenSubgraphClient,
            izumi::{IzumiPriceableSubgraphClient, IzumiSubgraphClient},
            lithos::{LithosPriceableSubgraphClient, LithosSubgraphClient},
            nuri::{NuriPriceableSubgraphClient, NuriSubgraphClient},
            pancake_v3::{PancakeV3PriceableSubgraphClient, PancakeV3SubgraphClient},
            stabull::{StabullPriceableSubgraphClient, StabullSubgraphClient},
            swaps::SwapsSubgraphClient,
            uniswap_v3::{UniswapV3PriceableSubgraphClient, UniswapV3SubgraphClient},
            uniswap_v4::{UniswapV4PriceableSubgraphClient, UniswapV4SubgraphClient},
        },
        erc4626::yearn::YearnClient,
        gmx_v1::GmxV1SubgraphClient,
        liquity_v2::LiquityV2SubgraphClient,
        metrom::MetromSubgraphClient,
        odyssey::OdysseySubgraphClient,
    },
    hypersync_indexed_fungible_assets::HypersyncIndexedFungibleAssetsClient,
    hypersync_indexed_velodrome::{
        HypersyncIndexedVelodromeClient, priceable::HypersyncIndexedVelodromePriceableClient,
    },
    safe_api::SafeApiClient,
    sui_indexer::{
        cetus::{CetusPriceableSuiClient, CetusSuiIndexerClient},
        metrom::MetromSuiIndexerClient,
    },
    svm_indexer::{
        metrom::MetromSvmIndexerClient,
        orca::{OrcaPriceableSvmIndexerClient, OrcaSvmIndexerClient},
    },
    the_graph_token_api::TheGraphTokenApiClient,
    traits::{
        aave_v3::AaveV3DataSource,
        amm::{
            BaseTokenAmmDataSource, PriceableAmmDataSource, SwapsAmmDataSource,
            carbon_liquidity::CarbonLiquidityProcessableAmmDataSource,
            concentrated_liquidity::ConcentratedLiquidityProcessableAmmDataSource,
            full_range_liquidity::FullRangeLiquidityProcessableAmmDataSource,
            mixed_liquidity::MixedLiquidityProcessableAmmDataSource, ticks::TicksAmmDataSource,
        },
        bridge::BridgeDataSource,
        erc4626::Erc4626DataSource,
        fungible_assets::FungibleAssetsDataSource,
        gmx_v1::GmxV1DataSource,
        liquity_v2::LiquityV2DataSource,
        metrom::MetromDataSource,
        multisigs::MultisigsDataSource,
        odyssey::OdysseyDataSource,
        tokenized_vault::TokenizedVaultDataSource,
    },
};

#[derive(Clone, Deserialize)]
#[serde(tag = "type")]
#[serde(rename_all = "kebab-case")]
pub enum DataSourceConfig {
    Api {
        url: String,
        api_key: Option<String>,
    },
    Db {
        db_connection_string: String,
        db_ca_certificate_path: Option<String>,
    },
}

#[derive(Deserialize)]
#[serde(tag = "provider", rename_all = "kebab-case")]
pub enum FungibleAssetsDataSourceConfig {
    Covalent {
        url: String,
        api_key: String,
    },
    TheGraphTokenApi {
        url: String,
        api_key: String,
        network: String,
    },
    HypersyncIndexed {
        db_connection_string: String,
        db_ca_certificate_path: Option<String>,
        indexer_endpoint: String,
    },
}

#[derive(Deserialize)]
pub struct PriceableDexDataSourceConfig {
    pub supports_get_all_pools_with_tvl: bool,
    pub fee_unit: Option<u32>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SubgraphSchemaVariant {
    Metrom,
    Official,
}

#[derive(Clone, Deserialize)]
#[serde(tag = "amm", rename_all = "kebab-case")]
pub enum AugmentedAmm {
    UniswapV3 {
        variant: SubgraphSchemaVariant,
    },
    AlgebraIntegral {
        variant: SubgraphSchemaVariant,
    },
    Croc,
    Carbon,
    Nuri,
    Velodrome {
        indexer_endpoint: String,
        chain_adapter_url: String,
        cl_factory_addresses: Vec<Address>,
    },
    PancakeV3,
    Izumi,
    Curve,
    BalancerV3 {
        gauges: Option<DataSourceConfig>,
    },
    Lithos,
    Hyperion,
    Thala,
    Stabull,
    UniswapV4,
    Orca {
        indexer_endpoint: String,
        api_url: String,
    },
    Cetus {
        indexer_endpoint: String,
        graphql_url: String,
        chain_adapter_url: String,
        package_id: Address,
    },
}

impl Display for AugmentedAmm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UniswapV3 { .. } => write!(f, "uniswap-v3"),
            Self::AlgebraIntegral { .. } => write!(f, "algebra-integral"),
            Self::Croc => write!(f, "croc"),
            Self::Carbon => write!(f, "carbon"),
            Self::Nuri => write!(f, "nuri"),
            Self::Velodrome { .. } => write!(f, "velodrome"),
            Self::PancakeV3 => write!(f, "pancake-v3"),
            Self::Izumi => write!(f, "izumi"),
            Self::Curve => write!(f, "curve"),
            Self::BalancerV3 { .. } => write!(f, "balancer-v3"),
            Self::Lithos { .. } => write!(f, "lithos"),
            Self::Hyperion { .. } => write!(f, "hyperion"),
            Self::Thala { .. } => write!(f, "thala"),
            Self::Stabull { .. } => write!(f, "stabull"),
            Self::UniswapV4 { .. } => write!(f, "uniswap-v4"),
            Self::Orca { .. } => write!(f, "orca"),
            Self::Cetus { .. } => write!(f, "cetus"),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "type")]
pub struct DexDataSourceConfig {
    #[serde[flatten]]
    pub amm: AugmentedAmm,
    #[serde[flatten]]
    pub source: DataSourceConfig,
    #[serde[flatten]]
    pub priceable: Option<PriceableDexDataSourceConfig>,
    pub alms: Option<HashMap<Alm, DataSourceConfig>>,
}

#[derive(Error, Debug)]
pub enum DataSourcesRegistryBuilderError {
    #[error("Unsupported data source type")]
    Unsupported,
    #[error("Missing API key")]
    MissingApiKey,
    #[error("Could not build GQL client")]
    GqlClient(#[from] GqlClientError),
    #[error("Could not build Reqwest client")]
    ReqwestClient(#[from] reqwest_middleware::reqwest::Error),
    #[error("Could not build DB client")]
    Db(#[from] DbConnectError),
    #[error("Could not build data source")]
    Other(#[from] anyhow::Error),
}

#[derive(Default)]
pub struct ProcessableDexesDataSourcesRegistry {
    pub concentrated_liquidity:
        HashMap<String, Box<dyn ConcentratedLiquidityProcessableAmmDataSource>>,
    pub full_range_liquidity: HashMap<String, Box<dyn FullRangeLiquidityProcessableAmmDataSource>>,
    pub carbon_liquidity: HashMap<String, Box<dyn CarbonLiquidityProcessableAmmDataSource>>,
    pub mixed_liquidity: HashMap<String, Box<dyn MixedLiquidityProcessableAmmDataSource>>,
}

#[derive(Default)]
pub struct DexesDataSourcesRegistry {
    pub processable: ProcessableDexesDataSourcesRegistry,
    pub priceable: HashMap<String, Box<dyn PriceableAmmDataSource>>,
    pub base_tokens: HashMap<String, Box<dyn BaseTokenAmmDataSource>>,
    pub swaps: HashMap<AmmPoolId, Box<dyn SwapsAmmDataSource>>,
}

#[derive(Default)]
pub struct DataSourcesRegistryBuilder {
    metrom: ByChainTypeAndId<Option<Box<dyn MetromDataSource>>>,
    dexes: ByChainTypeAndId<DexesDataSourcesRegistry>,
    liquity_v2s: ByChainTypeAndId<HashMap<String, Box<dyn LiquityV2DataSource>>>,
    gmx_v1s: ByChainTypeAndId<HashMap<String, Box<dyn GmxV1DataSource>>>,
    aave_v3s: ByChainTypeAndId<HashMap<String, Box<dyn AaveV3DataSource>>>,
    bridges: ByChainTypeAndId<HashMap<String, Box<dyn BridgeDataSource>>>,
    fungible_assets: ByChainTypeAndId<Arc<dyn FungibleAssetsDataSource>>,
    erc4626s: ByChainTypeAndId<HashMap<String, Box<dyn Erc4626DataSource>>>,
    odysseys: ByChainTypeAndId<HashMap<String, Box<dyn OdysseyDataSource>>>,
    multisigs: ByChainTypeAndId<Vec<Box<dyn MultisigsDataSource>>>,
    subgraph_heartbeat_urls: Vec<String>,
}

impl DataSourcesRegistryBuilder {
    pub async fn with_metrom(
        &mut self,
        chain_type: ChainType,
        chain_id: i32,
        source: DataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        let client: Box<dyn MetromDataSource> = match (chain_type, source) {
            (_, DataSourceConfig::Api { url, .. }) => {
                self.subgraph_heartbeat_urls.push(url.clone());
                Box::new(MetromSubgraphClient::new(url)?)
            }
            (
                ChainType::Aptos,
                DataSourceConfig::Db {
                    db_connection_string,
                    db_ca_certificate_path,
                },
            ) => Box::new(
                MetromAptosIndexerClient::new(
                    chain_id,
                    db_connection_string,
                    db_ca_certificate_path,
                )
                .await?,
            ),
            (
                ChainType::Svm,
                DataSourceConfig::Db {
                    db_connection_string,
                    db_ca_certificate_path,
                },
            ) => Box::new(
                MetromSvmIndexerClient::new(chain_id, db_connection_string, db_ca_certificate_path)
                    .await?,
            ),
            (
                ChainType::Sui,
                DataSourceConfig::Db {
                    db_connection_string,
                    db_ca_certificate_path,
                },
            ) => Box::new(
                MetromSuiIndexerClient::new(chain_id, db_connection_string, db_ca_certificate_path)
                    .await?,
            ),
            (ChainType::Evm, DataSourceConfig::Db { .. }) => {
                return Err(DataSourcesRegistryBuilderError::Unsupported);
            }
        };

        self.metrom
            .entry(chain_type)
            .or_default()
            .insert(chain_id, Some(client));
        Ok(())
    }

    pub async fn with_dex(
        &mut self,
        chain_type: ChainType,
        chain_id: i32,
        dex: String,
        source: DexDataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        let dexes = self
            .dexes
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default();

        let mut tokenized_vault_data_sources: Vec<Box<dyn TokenizedVaultDataSource>> = vec![];

        if let Some(sources) = source.alms {
            for (alm, source) in sources.into_iter() {
                let source: Box<dyn TokenizedVaultDataSource> = match source {
                    DataSourceConfig::Api { url, .. } => match alm {
                        Alm::Steer => {
                            self.subgraph_heartbeat_urls.push(url.clone());
                            Box::new(SteerSubgraphClient::new(url)?)
                        }
                        Alm::Ichi => {
                            self.subgraph_heartbeat_urls.push(url.clone());
                            Box::new(IchiSubgraphClient::new(url)?)
                        }
                        _ => return Err(DataSourcesRegistryBuilderError::Unsupported),
                    },
                    DataSourceConfig::Db {
                        db_connection_string,
                        db_ca_certificate_path,
                    } => match alm {
                        Alm::Goblin => Box::new(
                            GoblinAptosIndexerClient::new(
                                chain_id,
                                db_connection_string,
                                db_ca_certificate_path,
                            )
                            .await
                            .map_err(DataSourcesRegistryBuilderError::Db)?,
                        ),
                        _ => return Err(DataSourcesRegistryBuilderError::Unsupported),
                    },
                };

                tokenized_vault_data_sources.push(source);
            }
        }

        match source.amm {
            AugmentedAmm::UniswapV3 { variant } => {
                let url = register_subgraph_url(&mut self.subgraph_heartbeat_urls, source.source)?;
                dexes.processable.concentrated_liquidity.insert(
                    dex.clone(),
                    Box::new(UniswapV3SubgraphClient::new(
                        variant,
                        url.clone(),
                        tokenized_vault_data_sources,
                    )?),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(UniswapV3PriceableSubgraphClient::new(
                            variant,
                            dex,
                            url,
                            config.supports_get_all_pools_with_tvl,
                            config.fee_unit,
                        )?),
                    );
                }
            }
            AugmentedAmm::AlgebraIntegral { variant } => {
                let url = register_subgraph_url(&mut self.subgraph_heartbeat_urls, source.source)?;
                dexes.processable.concentrated_liquidity.insert(
                    dex.clone(),
                    Box::new(AlgebraIntegralSubgraphClient::new(
                        variant,
                        url.clone(),
                        tokenized_vault_data_sources,
                    )?),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(AlgebraIntegralPriceableSubgraphClient::new(
                            variant,
                            dex,
                            url,
                            config.supports_get_all_pools_with_tvl,
                            config.fee_unit,
                        )?),
                    );
                }
            }
            AugmentedAmm::Croc => {
                let url = register_subgraph_url(&mut self.subgraph_heartbeat_urls, source.source)?;
                dexes
                    .processable
                    .concentrated_liquidity
                    .insert(dex.clone(), Box::new(CrocSubgraphClient::new(url.clone())?));
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(CrocPriceableSubgraphClient::new(
                            dex,
                            url,
                            config.supports_get_all_pools_with_tvl,
                            config.fee_unit,
                        )?),
                    );
                }
            }
            AugmentedAmm::Carbon => {
                let url = register_subgraph_url(&mut self.subgraph_heartbeat_urls, source.source)?;
                dexes.processable.carbon_liquidity.insert(
                    dex.clone(),
                    Box::new(CarbonSubgraphClient::new(url.clone())?),
                );
                dexes.base_tokens.insert(
                    dex.clone(),
                    Box::new(CarbonBaseTokenSubgraphClient::new(dex, url)?),
                );
            }
            AugmentedAmm::Nuri => {
                let url = register_subgraph_url(&mut self.subgraph_heartbeat_urls, source.source)?;
                dexes
                    .processable
                    .mixed_liquidity
                    .insert(dex.clone(), Box::new(NuriSubgraphClient::new(url.clone())?));
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(NuriPriceableSubgraphClient::new(
                            dex,
                            url,
                            config.supports_get_all_pools_with_tvl,
                            config.fee_unit,
                        )?),
                    );
                }
            }
            AugmentedAmm::Velodrome {
                indexer_endpoint,
                chain_adapter_url,
                cl_factory_addresses,
            } => {
                let (db_connection_string, db_ca_certificate_path) =
                    extract_db_config_from_data_source(source.source)?;
                dexes.processable.concentrated_liquidity.insert(
                    dex.clone(),
                    Box::new(
                        HypersyncIndexedVelodromeClient::new(
                            chain_id,
                            db_connection_string.clone(),
                            db_ca_certificate_path.clone(),
                            indexer_endpoint,
                        )
                        .await?,
                    ),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(
                            HypersyncIndexedVelodromePriceableClient::new(
                                chain_id,
                                db_connection_string,
                                db_ca_certificate_path,
                                chain_adapter_url,
                                cl_factory_addresses.into_iter().collect(),
                                dex,
                                config.fee_unit,
                            )
                            .await?,
                        ),
                    );
                }
            }
            AugmentedAmm::PancakeV3 => {
                let url = register_subgraph_url(&mut self.subgraph_heartbeat_urls, source.source)?;
                dexes.processable.concentrated_liquidity.insert(
                    dex.clone(),
                    Box::new(PancakeV3SubgraphClient::new(
                        url.clone(),
                        tokenized_vault_data_sources,
                    )?),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(PancakeV3PriceableSubgraphClient::new(
                            dex,
                            url,
                            config.supports_get_all_pools_with_tvl,
                            config.fee_unit,
                        )?),
                    );
                }
            }
            AugmentedAmm::Izumi => {
                let url = register_subgraph_url(&mut self.subgraph_heartbeat_urls, source.source)?;
                dexes.processable.concentrated_liquidity.insert(
                    dex.clone(),
                    Box::new(IzumiSubgraphClient::new(
                        url.clone(),
                        tokenized_vault_data_sources,
                    )?),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(IzumiPriceableSubgraphClient::new(
                            dex,
                            url,
                            config.supports_get_all_pools_with_tvl,
                            config.fee_unit,
                        )?),
                    );
                }
            }
            AugmentedAmm::Curve => {
                let url = register_subgraph_url(&mut self.subgraph_heartbeat_urls, source.source)?;
                dexes.base_tokens.insert(
                    dex.clone(),
                    Box::new(CurveBaseTokenSubgraphClient::new(dex, url)?),
                );
            }
            AugmentedAmm::BalancerV3 { gauges } => {
                if let Some(source) = gauges {
                    let url = match source {
                        DataSourceConfig::Api { url, .. } => url,
                        DataSourceConfig::Db { .. } => {
                            return Err(DataSourcesRegistryBuilderError::Unsupported);
                        }
                    };

                    self.subgraph_heartbeat_urls.push(url.clone());
                    tokenized_vault_data_sources
                        .push(Box::new(BalancerV3GaugesSubgraphClient::new(url)?));
                }

                let url = register_subgraph_url(&mut self.subgraph_heartbeat_urls, source.source)?;

                dexes.processable.full_range_liquidity.insert(
                    dex.clone(),
                    Box::new(BalancerV3SubgraphClient::new(
                        url.clone(),
                        tokenized_vault_data_sources,
                    )?),
                );

                dexes.base_tokens.insert(
                    dex.clone(),
                    Box::new(BalancerV3BaseTokenSubgraphClient::new(dex, url)?),
                );
            }
            AugmentedAmm::Lithos => {
                let url = register_subgraph_url(&mut self.subgraph_heartbeat_urls, source.source)?;
                dexes.processable.full_range_liquidity.insert(
                    dex.clone(),
                    Box::new(LithosSubgraphClient::new(url.clone())?),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(LithosPriceableSubgraphClient::new(
                            dex,
                            url,
                            config.supports_get_all_pools_with_tvl,
                        )?),
                    );
                }
            }
            AugmentedAmm::Hyperion => {
                let (db_connection_string, db_ca_certificate_path) =
                    extract_db_config_from_data_source(source.source)?;
                dexes.processable.concentrated_liquidity.insert(
                    dex.clone(),
                    Box::new(
                        HyperionAptosIndexerClient::new(
                            chain_id,
                            db_connection_string.clone(),
                            db_ca_certificate_path.clone(),
                            tokenized_vault_data_sources,
                        )
                        .await?,
                    ),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(
                            HyperionPriceableAptosIndexerClient::new(
                                chain_id,
                                db_connection_string,
                                db_ca_certificate_path,
                                config.supports_get_all_pools_with_tvl,
                                config.fee_unit,
                                dex,
                            )
                            .await?,
                        ),
                    );
                }
            }
            AugmentedAmm::Orca {
                indexer_endpoint,
                api_url,
            } => {
                let (db_connection_string, db_ca_certificate_path) =
                    extract_db_config_from_data_source(source.source)?;
                dexes.processable.concentrated_liquidity.insert(
                    dex.clone(),
                    Box::new(
                        OrcaSvmIndexerClient::new(
                            chain_id,
                            db_connection_string.clone(),
                            db_ca_certificate_path.clone(),
                            indexer_endpoint,
                        )
                        .await?,
                    ),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(
                            OrcaPriceableSvmIndexerClient::new(
                                chain_id,
                                db_connection_string,
                                db_ca_certificate_path,
                                api_url,
                                dex,
                                config.fee_unit,
                                config.supports_get_all_pools_with_tvl,
                            )
                            .await?,
                        ),
                    );
                }
            }
            AugmentedAmm::Cetus {
                indexer_endpoint,
                graphql_url,
                chain_adapter_url,
                package_id,
            } => {
                let (db_connection_string, db_ca_certificate_path) =
                    extract_db_config_from_data_source(source.source)?;
                dexes.processable.concentrated_liquidity.insert(
                    dex.clone(),
                    Box::new(
                        CetusSuiIndexerClient::new(
                            chain_id,
                            db_connection_string.clone(),
                            db_ca_certificate_path.clone(),
                            graphql_url.clone(),
                            indexer_endpoint,
                        )
                        .await?,
                    ),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(
                            CetusPriceableSuiClient::new(
                                chain_id,
                                db_connection_string,
                                db_ca_certificate_path,
                                graphql_url,
                                chain_adapter_url,
                                package_id,
                                dex,
                                config.fee_unit,
                                config.supports_get_all_pools_with_tvl,
                            )
                            .await?,
                        ),
                    );
                }
            }
            AugmentedAmm::Thala => {
                let (db_connection_string, db_ca_certificate_path) =
                    extract_db_config_from_data_source(source.source)?;
                dexes.processable.concentrated_liquidity.insert(
                    dex.clone(),
                    Box::new(
                        ThalaAptosIndexerClient::new(
                            chain_id,
                            db_connection_string.clone(),
                            db_ca_certificate_path.clone(),
                        )
                        .await?,
                    ),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(
                            ThalaPriceableAptosIndexerClient::new(
                                chain_id,
                                db_connection_string,
                                db_ca_certificate_path,
                                config.supports_get_all_pools_with_tvl,
                                config.fee_unit,
                                dex,
                            )
                            .await?,
                        ),
                    );
                }
            }
            AugmentedAmm::Stabull => {
                let url = register_subgraph_url(&mut self.subgraph_heartbeat_urls, source.source)?;
                dexes.processable.full_range_liquidity.insert(
                    dex.clone(),
                    Box::new(StabullSubgraphClient::new(url.clone())?),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(StabullPriceableSubgraphClient::new(
                            dex,
                            url,
                            config.supports_get_all_pools_with_tvl,
                        )?),
                    );
                }
            }
            AugmentedAmm::UniswapV4 => {
                let url = register_subgraph_url(&mut self.subgraph_heartbeat_urls, source.source)?;
                dexes.processable.concentrated_liquidity.insert(
                    dex.clone(),
                    Box::new(UniswapV4SubgraphClient::new(
                        url.clone(),
                        tokenized_vault_data_sources,
                    )?),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(UniswapV4PriceableSubgraphClient::new(
                            dex,
                            url,
                            config.supports_get_all_pools_with_tvl,
                            config.fee_unit,
                        )?),
                    );
                }
            }
        };

        Ok(())
    }

    pub fn with_swaps(
        &mut self,
        chain_type: ChainType,
        chain_id: i32,
        pool_id: AmmPoolId,
        source: DataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        let url = match source {
            DataSourceConfig::Api { url, .. } => url,
            DataSourceConfig::Db { .. } => {
                return Err(DataSourcesRegistryBuilderError::Unsupported);
            }
        };

        self.subgraph_heartbeat_urls.push(url.clone());

        self.dexes
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .swaps
            .insert(pool_id, Box::new(SwapsSubgraphClient::new(url)?));

        Ok(())
    }

    pub fn with_liquity_v2(
        &mut self,
        chain_type: ChainType,
        chain_id: i32,
        brand: String,
        source: DataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        let client: Box<dyn LiquityV2DataSource> = match source {
            DataSourceConfig::Api { url, .. } => {
                self.subgraph_heartbeat_urls.push(url.clone());
                Box::new(LiquityV2SubgraphClient::new(url)?)
            }
            DataSourceConfig::Db { .. } => {
                return Err(DataSourcesRegistryBuilderError::Unsupported);
            }
        };

        self.liquity_v2s
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .insert(brand, client);

        Ok(())
    }

    pub fn with_gmx_v1(
        &mut self,
        chain_type: ChainType,
        chain_id: i32,
        brand: String,
        source: DataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        let client: Box<dyn GmxV1DataSource> = match source {
            DataSourceConfig::Api { url, .. } => {
                self.subgraph_heartbeat_urls.push(url.clone());
                Box::new(GmxV1SubgraphClient::new(url)?)
            }
            DataSourceConfig::Db { .. } => {
                return Err(DataSourcesRegistryBuilderError::Unsupported);
            }
        };

        self.gmx_v1s
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .insert(brand, client);

        Ok(())
    }

    pub async fn with_aave_v3(
        &mut self,
        chain_type: ChainType,
        chain_id: i32,
        brand: String,
        source: DataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        let client: Box<dyn AaveV3DataSource> = match source {
            DataSourceConfig::Db {
                db_connection_string,
                db_ca_certificate_path,
            } => Box::new(
                AaveV3AptosIndexerClient::new(
                    chain_id,
                    db_connection_string,
                    db_ca_certificate_path,
                )
                .await?,
            ),
            DataSourceConfig::Api { url, .. } => {
                self.subgraph_heartbeat_urls.push(url.clone());
                Box::new(AaveV3SubgraphClient::new(url)?)
            }
        };

        self.aave_v3s
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .insert(brand, client);

        Ok(())
    }

    pub async fn with_bridge(
        &mut self,
        chain_type: ChainType,
        chain_id: i32,
        brand: String,
        source: DataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        let bridges = self
            .bridges
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default();

        match source {
            DataSourceConfig::Db {
                db_connection_string,
                db_ca_certificate_path,
            } => {
                bridges.insert(
                    brand.clone(),
                    Box::new(
                        LayerZeroAptosIndexerClient::new(
                            chain_id,
                            db_connection_string,
                            db_ca_certificate_path,
                        )
                        .await?,
                    ),
                );
            }
            DataSourceConfig::Api { .. } => {
                return Err(DataSourcesRegistryBuilderError::Unsupported);
            }
        };

        Ok(())
    }

    pub async fn with_fungible_assets(
        &mut self,
        chain_type: ChainType,
        chain_id: i32,
        source: FungibleAssetsDataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        let data_source: Arc<dyn FungibleAssetsDataSource> = match (chain_type, source) {
            (ChainType::Evm, FungibleAssetsDataSourceConfig::Covalent { url, api_key }) => {
                Arc::new(CovalentApiClient::new(chain_id, url, api_key)?)
            }
            (
                ChainType::Evm,
                FungibleAssetsDataSourceConfig::TheGraphTokenApi {
                    url,
                    api_key,
                    network,
                },
            ) => Arc::new(TheGraphTokenApiClient::new(url, api_key, network)?),
            (
                ChainType::Evm,
                FungibleAssetsDataSourceConfig::HypersyncIndexed {
                    db_connection_string,
                    db_ca_certificate_path,
                    indexer_endpoint,
                },
            ) => Arc::new(
                HypersyncIndexedFungibleAssetsClient::new(
                    chain_id,
                    db_connection_string,
                    db_ca_certificate_path,
                    indexer_endpoint,
                )
                .await?,
            ),
            (ChainType::Aptos | ChainType::Svm | ChainType::Sui, _) => {
                return Err(DataSourcesRegistryBuilderError::Unsupported);
            }
        };

        self.fungible_assets
            .entry(chain_type)
            .or_default()
            .insert(chain_id, data_source);

        Ok(())
    }

    pub fn with_erc4626(
        &mut self,
        chain_type: ChainType,
        chain_id: i32,
        brand: String,
        source: DataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        let client: Box<dyn Erc4626DataSource> = match (brand.as_str(), source) {
            ("yearn", DataSourceConfig::Api { url, .. }) => {
                Box::new(YearnClient::new(chain_id, url)?)
            }
            _ => return Err(DataSourcesRegistryBuilderError::Unsupported),
        };

        self.erc4626s
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .insert(brand, client);

        Ok(())
    }

    pub async fn with_multisigs(
        &mut self,
        chain_type: ChainType,
        chain_id: i32,
        source: DataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        let data_source: Box<dyn MultisigsDataSource> = match source {
            DataSourceConfig::Api { url, api_key } => Box::new(SafeApiClient::new(
                url,
                api_key.ok_or(DataSourcesRegistryBuilderError::MissingApiKey)?,
            )?),
            DataSourceConfig::Db { .. } => {
                return Err(DataSourcesRegistryBuilderError::Unsupported);
            }
        };

        self.multisigs
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .push(data_source);

        Ok(())
    }

    pub fn with_odyssey(
        &mut self,
        chain_type: ChainType,
        chain_id: i32,
        brand: String,
        source: DataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        let client: Box<dyn OdysseyDataSource> = match source {
            DataSourceConfig::Api { url, .. } => {
                self.subgraph_heartbeat_urls.push(url.clone());
                Box::new(OdysseySubgraphClient::new(url)?)
            }
            DataSourceConfig::Db { .. } => {
                return Err(DataSourcesRegistryBuilderError::Unsupported);
            }
        };

        self.odysseys
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .insert(brand, client);

        Ok(())
    }

    pub fn build(self) -> DataSourcesRegistry {
        DataSourcesRegistry {
            metrom: self.metrom,
            dexes: self.dexes,
            liquity_v2s: self.liquity_v2s,
            gmx_v1s: self.gmx_v1s,
            aave_v3s: self.aave_v3s,
            bridges: self.bridges,
            fungible_assets: self.fungible_assets,
            erc4626s: self.erc4626s,
            multisigs: self.multisigs,
            odysseys: self.odysseys,
            subgraph_heartbeat_urls: self.subgraph_heartbeat_urls,
        }
    }
}

fn extract_api_url_from_data_source(
    source: DataSourceConfig,
) -> Result<String, DataSourcesRegistryBuilderError> {
    match source {
        DataSourceConfig::Api { url, .. } => Ok(url),
        DataSourceConfig::Db { .. } => Err(DataSourcesRegistryBuilderError::Unsupported),
    }
}

fn register_subgraph_url(
    urls: &mut Vec<String>,
    source: DataSourceConfig,
) -> Result<String, DataSourcesRegistryBuilderError> {
    let url = extract_api_url_from_data_source(source)?;
    urls.push(url.clone());
    Ok(url)
}

fn extract_db_config_from_data_source(
    source: DataSourceConfig,
) -> Result<(String, Option<String>), DataSourcesRegistryBuilderError> {
    match source {
        DataSourceConfig::Db {
            db_connection_string,
            db_ca_certificate_path,
        } => Ok((db_connection_string, db_ca_certificate_path)),
        DataSourceConfig::Api { .. } => Err(DataSourcesRegistryBuilderError::Unsupported),
    }
}

#[derive(Error, Debug)]
pub enum DataSourcesRegistryError {
    #[error("No Metrom data source in the registry")]
    Metrom,
    #[error("No {0} dex data source with specified type is in the registry")]
    Dex(String),
    #[error("No swaps dex data source for pool {0} is in the registry")]
    SwapsDex(AmmPoolId),
    #[error("No {0} Liquity v2 data source is in the registry")]
    LiquityV2(String),
    #[error("No {0} Aave v3 data source is in the registry")]
    AaveV3(String),
    #[error("No {0} GMX v1 data source is in the registry")]
    GmxV1(String),
    #[error("No {0} bridge data source is in the registry")]
    Bridge(String),
    #[error("No fungible asset data source is in the registry")]
    FungibleAsset,
    #[error("No {0} ERC-4626 vault data source is in the registry")]
    Erc4626Vault(String),
    #[error("No {0} Odyssey data source is in the registry")]
    Odyssey(String),
}

pub struct DataSourcesRegistry {
    pub metrom: ByChainTypeAndId<Option<Box<dyn MetromDataSource>>>,
    pub dexes: ByChainTypeAndId<DexesDataSourcesRegistry>,
    pub liquity_v2s: ByChainTypeAndId<HashMap<String, Box<dyn LiquityV2DataSource>>>,
    pub gmx_v1s: ByChainTypeAndId<HashMap<String, Box<dyn GmxV1DataSource>>>,
    pub aave_v3s: ByChainTypeAndId<HashMap<String, Box<dyn AaveV3DataSource>>>,
    pub bridges: ByChainTypeAndId<HashMap<String, Box<dyn BridgeDataSource>>>,
    pub fungible_assets: ByChainTypeAndId<Arc<dyn FungibleAssetsDataSource>>,
    pub erc4626s: ByChainTypeAndId<HashMap<String, Box<dyn Erc4626DataSource>>>,
    pub multisigs: ByChainTypeAndId<Vec<Box<dyn MultisigsDataSource>>>,
    pub odysseys: ByChainTypeAndId<HashMap<String, Box<dyn OdysseyDataSource>>>,
    subgraph_heartbeat_urls: Vec<String>,
}

impl DataSourcesRegistry {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        metrom: ByChainTypeAndId<Option<Box<dyn MetromDataSource>>>,
        dexes: ByChainTypeAndId<DexesDataSourcesRegistry>,
        liquity_v2s: ByChainTypeAndId<HashMap<String, Box<dyn LiquityV2DataSource>>>,
        gmx_v1s: ByChainTypeAndId<HashMap<String, Box<dyn GmxV1DataSource>>>,
        aave_v3s: ByChainTypeAndId<HashMap<String, Box<dyn AaveV3DataSource>>>,
        bridges: ByChainTypeAndId<HashMap<String, Box<dyn BridgeDataSource>>>,
        fungible_assets: ByChainTypeAndId<Arc<dyn FungibleAssetsDataSource>>,
        erc4626s: ByChainTypeAndId<HashMap<String, Box<dyn Erc4626DataSource>>>,
        multisigs: ByChainTypeAndId<Vec<Box<dyn MultisigsDataSource>>>,
        odysseys: ByChainTypeAndId<HashMap<String, Box<dyn OdysseyDataSource>>>,
    ) -> Self {
        Self {
            metrom,
            dexes,
            liquity_v2s,
            gmx_v1s,
            aave_v3s,
            bridges,
            fungible_assets,
            erc4626s,
            multisigs,
            odysseys,
            subgraph_heartbeat_urls: Vec::new(),
        }
    }

    pub fn subgraph_heartbeat_urls(&self) -> &[String] {
        &self.subgraph_heartbeat_urls
    }

    pub fn builder() -> DataSourcesRegistryBuilder {
        DataSourcesRegistryBuilder::default()
    }

    pub fn priceable_dexes(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> impl Iterator<Item = (&String, &Box<dyn PriceableAmmDataSource>)> {
        static EMPTY: LazyLock<HashMap<String, Box<dyn PriceableAmmDataSource>>> =
            LazyLock::new(HashMap::new);

        self.dexes
            .get(&chain_type)
            .and_then(|by_chain_type| by_chain_type.get(&chain_id))
            .map(|by_chain_id| &by_chain_id.priceable)
            .unwrap_or(&*EMPTY)
            .iter()
    }

    pub fn base_token_dexes(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> impl Iterator<Item = (&String, &Box<dyn BaseTokenAmmDataSource>)> {
        static EMPTY: LazyLock<HashMap<String, Box<dyn BaseTokenAmmDataSource>>> =
            LazyLock::new(HashMap::new);

        self.dexes
            .get(&chain_type)
            .and_then(|by_chain_type| by_chain_type.get(&chain_id))
            .map(|by_chain_id| &by_chain_id.base_tokens)
            .unwrap_or(&*EMPTY)
            .iter()
    }

    pub fn tick_enabled_dexes(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> Box<dyn Iterator<Item = (&String, &dyn TicksAmmDataSource)> + '_> {
        if let Some(by_chain_id) = self
            .dexes
            .get(&chain_type)
            .and_then(|by_chain_type| by_chain_type.get(&chain_id))
        {
            let concentrated = by_chain_id
                .processable
                .concentrated_liquidity
                .iter()
                .map(|(k, v)| (k, v.as_ref() as &dyn TicksAmmDataSource));
            let carbon = by_chain_id
                .processable
                .carbon_liquidity
                .iter()
                .map(|(k, v)| (k, v.as_ref() as &dyn TicksAmmDataSource));
            let mixed = by_chain_id
                .processable
                .mixed_liquidity
                .iter()
                .map(|(k, v)| (k, v.as_ref() as &dyn TicksAmmDataSource));
            return Box::new(concentrated.chain(carbon).chain(mixed));
        }

        Box::new(std::iter::empty())
    }

    pub fn liquity_v2s(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> impl Iterator<Item = (&String, &Box<dyn LiquityV2DataSource>)> {
        static EMPTY: LazyLock<HashMap<String, Box<dyn LiquityV2DataSource>>> =
            LazyLock::new(HashMap::new);

        self.liquity_v2s
            .get(&chain_type)
            .and_then(|by_chain_type| by_chain_type.get(&chain_id))
            .unwrap_or(&*EMPTY)
            .iter()
    }

    pub fn gmx_v1s(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> impl Iterator<Item = (&String, &Box<dyn GmxV1DataSource>)> {
        static EMPTY: LazyLock<HashMap<String, Box<dyn GmxV1DataSource>>> =
            LazyLock::new(HashMap::new);

        self.gmx_v1s
            .get(&chain_type)
            .and_then(|by_chain_type| by_chain_type.get(&chain_id))
            .unwrap_or(&*EMPTY)
            .iter()
    }

    pub fn aave_v3s(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> impl Iterator<Item = (&String, &Box<dyn AaveV3DataSource>)> {
        static EMPTY: LazyLock<HashMap<String, Box<dyn AaveV3DataSource>>> =
            LazyLock::new(HashMap::new);

        self.aave_v3s
            .get(&chain_type)
            .and_then(|by_chain_type| by_chain_type.get(&chain_id))
            .unwrap_or(&*EMPTY)
            .iter()
    }

    pub fn bridges(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> impl Iterator<Item = (&String, &Box<dyn BridgeDataSource>)> {
        static EMPTY: LazyLock<HashMap<String, Box<dyn BridgeDataSource>>> =
            LazyLock::new(HashMap::new);

        self.bridges
            .get(&chain_type)
            .and_then(|by_chain_type| by_chain_type.get(&chain_id))
            .unwrap_or(&*EMPTY)
            .iter()
    }

    pub fn multisigs(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> impl Iterator<Item = &Box<dyn MultisigsDataSource>> {
        static EMPTY: LazyLock<Vec<Box<dyn MultisigsDataSource>>> = LazyLock::new(Vec::new);

        self.multisigs
            .get(&chain_type)
            .and_then(|by_chain_type| by_chain_type.get(&chain_id))
            .unwrap_or(&*EMPTY)
            .iter()
    }

    pub fn odysseys(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> impl Iterator<Item = (&String, &Box<dyn OdysseyDataSource>)> {
        static EMPTY: LazyLock<HashMap<String, Box<dyn OdysseyDataSource>>> =
            LazyLock::new(HashMap::new);

        self.odysseys
            .get(&chain_type)
            .and_then(|by_chain_type| by_chain_type.get(&chain_id))
            .unwrap_or(&*EMPTY)
            .iter()
    }

    pub fn try_get_metrom(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> Result<&dyn MetromDataSource, DataSourcesRegistryError> {
        Ok(self
            .metrom
            .get(&chain_type)
            .and_then(|by_chain_type| by_chain_type.get(&chain_id))
            .ok_or(DataSourcesRegistryError::Metrom)?
            .as_ref()
            .ok_or(DataSourcesRegistryError::Metrom)?
            .as_ref())
    }

    pub fn try_get_concentrated_liquidity_processable_dex(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        dex: &String,
    ) -> Result<&dyn ConcentratedLiquidityProcessableAmmDataSource, DataSourcesRegistryError> {
        Ok(self
            .dexes
            .get(&chain_type)
            .and_then(|by_chain_type| by_chain_type.get(&chain_id))
            .and_then(|by_chain_id| by_chain_id.processable.concentrated_liquidity.get(dex))
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .as_ref())
    }

    pub fn try_get_full_range_liquidity_processable_dex(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        dex: &String,
    ) -> Result<&dyn FullRangeLiquidityProcessableAmmDataSource, DataSourcesRegistryError> {
        Ok(self
            .dexes
            .get(&chain_type)
            .and_then(|by_chain_type| by_chain_type.get(&chain_id))
            .and_then(|by_chain_id| by_chain_id.processable.full_range_liquidity.get(dex))
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .as_ref())
    }

    pub fn try_get_carbon_liquidity_processable_dex(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        dex: &String,
    ) -> Result<&dyn CarbonLiquidityProcessableAmmDataSource, DataSourcesRegistryError> {
        Ok(self
            .dexes
            .get(&chain_type)
            .and_then(|by_chain_type| by_chain_type.get(&chain_id))
            .and_then(|by_chain_id| by_chain_id.processable.carbon_liquidity.get(dex))
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .as_ref())
    }

    pub fn try_get_mixed_liquidity_processable_dex(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        dex: &String,
    ) -> Result<&dyn MixedLiquidityProcessableAmmDataSource, DataSourcesRegistryError> {
        Ok(self
            .dexes
            .get(&chain_type)
            .and_then(|by_chain_type| by_chain_type.get(&chain_id))
            .and_then(|by_chain_id| by_chain_id.processable.mixed_liquidity.get(dex))
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .as_ref())
    }

    pub fn try_get_priceable_dex(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        dex: &String,
    ) -> Result<&dyn PriceableAmmDataSource, DataSourcesRegistryError> {
        Ok(self
            .dexes
            .get(&chain_type)
            .and_then(|by_chain_type| by_chain_type.get(&chain_id))
            .and_then(|by_chain_id| by_chain_id.priceable.get(dex))
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .as_ref())
    }

    pub fn try_get_base_token_dex(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        dex: &String,
    ) -> Result<&dyn BaseTokenAmmDataSource, DataSourcesRegistryError> {
        Ok(self
            .dexes
            .get(&chain_type)
            .and_then(|by_chain_type| by_chain_type.get(&chain_id))
            .and_then(|by_chain_id| by_chain_id.base_tokens.get(dex))
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .as_ref())
    }

    pub fn try_get_swaps_dex(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        pool_id: AmmPoolId,
    ) -> Result<&dyn SwapsAmmDataSource, DataSourcesRegistryError> {
        Ok(self
            .dexes
            .get(&chain_type)
            .ok_or(DataSourcesRegistryError::SwapsDex(pool_id))?
            .get(&chain_id)
            .ok_or(DataSourcesRegistryError::SwapsDex(pool_id))?
            .swaps
            .get(&pool_id)
            .ok_or(DataSourcesRegistryError::SwapsDex(pool_id))?
            .as_ref())
    }

    pub fn try_get_liquity_v2(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        brand: &String,
    ) -> Result<&dyn LiquityV2DataSource, DataSourcesRegistryError> {
        Ok(self
            .liquity_v2s
            .get(&chain_type)
            .ok_or(DataSourcesRegistryError::LiquityV2(brand.clone()))?
            .get(&chain_id)
            .ok_or(DataSourcesRegistryError::LiquityV2(brand.clone()))?
            .get(brand)
            .ok_or(DataSourcesRegistryError::LiquityV2(brand.clone()))?
            .as_ref())
    }

    pub fn try_get_gmx_v1(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        brand: &String,
    ) -> Result<&dyn GmxV1DataSource, DataSourcesRegistryError> {
        Ok(self
            .gmx_v1s
            .get(&chain_type)
            .ok_or(DataSourcesRegistryError::GmxV1(brand.clone()))?
            .get(&chain_id)
            .ok_or(DataSourcesRegistryError::GmxV1(brand.clone()))?
            .get(brand)
            .ok_or(DataSourcesRegistryError::GmxV1(brand.clone()))?
            .as_ref())
    }

    pub fn try_get_aave_v3(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        brand: &String,
    ) -> Result<&dyn AaveV3DataSource, DataSourcesRegistryError> {
        Ok(self
            .aave_v3s
            .get(&chain_type)
            .ok_or(DataSourcesRegistryError::AaveV3(brand.clone()))?
            .get(&chain_id)
            .ok_or(DataSourcesRegistryError::AaveV3(brand.clone()))?
            .get(brand)
            .ok_or(DataSourcesRegistryError::AaveV3(brand.clone()))?
            .as_ref())
    }

    pub fn try_get_bridge(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        brand: &String,
    ) -> Result<&dyn BridgeDataSource, DataSourcesRegistryError> {
        Ok(self
            .bridges
            .get(&chain_type)
            .ok_or(DataSourcesRegistryError::Bridge(brand.clone()))?
            .get(&chain_id)
            .ok_or(DataSourcesRegistryError::Bridge(brand.clone()))?
            .get(brand)
            .ok_or(DataSourcesRegistryError::Bridge(brand.clone()))?
            .as_ref())
    }

    pub fn try_get_fungible_asset(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> Result<&dyn FungibleAssetsDataSource, DataSourcesRegistryError> {
        Ok(self
            .fungible_assets
            .get(&chain_type)
            .ok_or(DataSourcesRegistryError::FungibleAsset)?
            .get(&chain_id)
            .ok_or(DataSourcesRegistryError::FungibleAsset)?
            .as_ref())
    }

    pub fn erc4626s(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> impl Iterator<Item = (&String, &Box<dyn Erc4626DataSource>)> {
        static EMPTY: LazyLock<HashMap<String, Box<dyn Erc4626DataSource>>> =
            LazyLock::new(HashMap::new);

        self.erc4626s
            .get(&chain_type)
            .and_then(|by_chain_type| by_chain_type.get(&chain_id))
            .unwrap_or(&*EMPTY)
            .iter()
    }

    pub fn try_get_erc4626_vault(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        brand: &String,
    ) -> Result<&dyn Erc4626DataSource, DataSourcesRegistryError> {
        Ok(self
            .erc4626s
            .get(&chain_type)
            .ok_or(DataSourcesRegistryError::Erc4626Vault(brand.clone()))?
            .get(&chain_id)
            .ok_or(DataSourcesRegistryError::Erc4626Vault(brand.clone()))?
            .get(brand)
            .ok_or(DataSourcesRegistryError::Erc4626Vault(brand.clone()))?
            .as_ref())
    }

    pub fn try_get_odyssey(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        brand: &String,
    ) -> Result<&dyn OdysseyDataSource, DataSourcesRegistryError> {
        Ok(self
            .odysseys
            .get(&chain_type)
            .ok_or(DataSourcesRegistryError::Bridge(brand.clone()))?
            .get(&chain_id)
            .ok_or(DataSourcesRegistryError::Bridge(brand.clone()))?
            .get(brand)
            .ok_or(DataSourcesRegistryError::Bridge(brand.clone()))?
            .as_ref())
    }
}
