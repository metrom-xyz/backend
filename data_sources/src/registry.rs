use std::{collections::HashMap, sync::LazyLock};

use metrom_commons::{
    db::DbConnectError,
    types::{
        ByChainTypeAndId, alm::Alm, amm::Amm, amm_pool_id::AmmPoolId,
        amm_pool_id_algorithm::AmmPoolIdAlgorithm, chain_type::ChainType,
    },
};
use serde::Deserialize;
use thiserror::Error;

use crate::{
    aptos_indexer::{
        aave_v3::AaveV3AptosIndexerClient, layer_zero::LayerZeroAptosIndexerClient,
        metrom::MetromAptosIndexerClient,
    },
    clients::gql::GqlClientError,
    gql::{
        alm::steer::SteerSubgraphClient,
        amms::{
            algebra_integral::{
                AlgebraIntegralPriceableSubgraphClient, AlgebraIntegralSubgraphClient,
            },
            carbon::{CarbonPriceableSubgraphClient, CarbonSubgraphClient},
            croc::{CrocPriceableSubgraphClient, CrocSubgraphClient},
            curve::{CurveBaseTokenSubgraphClient, CurveSubgraphClient},
            izumi::{IzumiPriceableSubgraphClient, IzumiSubgraphClient},
            nuri::{NuriPriceableSubgraphClient, NuriSubgraphClient},
            pancake_v3::{PancakeV3PriceableSubgraphClient, PancakeV3SubgraphClient},
            swaps::SwapsSubgraphClient,
            uniswap_v3::{UniswapV3PriceableSubgraphClient, UniswapV3SubgraphClient},
            velodrome::{VelodromePriceableSubgraphClient, VelodromeSubgraphClient},
        },
        aptos_indexer_api::fungible_assets::AptosIndexerApiFungibleAssetsClient,
        gmx_v1::GmxV1SubgraphClient,
        liquity_v2::LiquityV2SubgraphClient,
        metrom::MetromSubgraphClient,
    },
    traits::{
        aave_v3::AaveV3DataSource,
        alm::AlmDataSource,
        amm::{
            BaseTokenAmmDataSource, PriceableAmmDataSource, SwapsAmmDataSource,
            carbon_liquidity::CarbonLiquidityProcessableAmmDataSource,
            concentrated_liquidity::ConcentratedLiquidityProcessableAmmDataSource,
            full_range_liquidity::FullRangeLiquidityProcessableAmmDataSource,
            mixed_liquidity::MixedLiquidityProcessableAmmDataSource, ticks::TicksAmmDataSource,
        },
        bridge::BridgeDataSource,
        fungible_assets::FungibleAssetsDataSource,
        gmx_v1::GmxV1DataSource,
        liquity_v2::LiquityV2DataSource,
        metrom::MetromDataSource,
    },
};

#[derive(Deserialize)]
#[serde(tag = "type")]
#[serde(rename_all = "kebab-case")]
pub enum DataSourceConfig {
    Subgraph {
        url: String,
    },
    AptosIndexer {
        db_connection_string: String,
        db_ca_certificate_path: Option<String>,
    },
    AptosIndexerApi {
        url: String,
        api_token: String,
    },
}

#[derive(Deserialize)]
pub struct PriceableDexDataSourceConfig {
    pub supports_get_all_pools_with_tvl: bool,
    pub fee_unit: Option<u32>,
    pub pool_id_algorithm: Option<AmmPoolIdAlgorithm>,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
pub struct DexDataSourceConfig {
    pub amm: Amm,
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
    #[error("Could not build GQL client")]
    GqlClient(#[from] GqlClientError),
    #[error("Could not build DB client")]
    Db(#[from] DbConnectError),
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
    fungible_assets: ByChainTypeAndId<Box<dyn FungibleAssetsDataSource>>,
}

impl DataSourcesRegistryBuilder {
    pub async fn with_metrom(
        &mut self,
        chain_type: ChainType,
        chain_id: i32,
        source: DataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        self.metrom.entry(chain_type).or_default().insert(
            chain_id,
            match source {
                DataSourceConfig::Subgraph { url } => {
                    Some(Box::new(MetromSubgraphClient::new(url)?))
                }
                DataSourceConfig::AptosIndexer {
                    db_connection_string,
                    db_ca_certificate_path,
                } => Some(Box::new(
                    MetromAptosIndexerClient::new(
                        chain_id,
                        db_connection_string,
                        db_ca_certificate_path,
                    )
                    .await?,
                )),
                DataSourceConfig::AptosIndexerApi { .. } => {
                    return Err(DataSourcesRegistryBuilderError::Unsupported);
                }
            },
        );
        Ok(())
    }

    pub fn with_dex(
        &mut self,
        chain_type: ChainType,
        chain_id: i32,
        dex: String,
        source: DexDataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        let url = match source.source {
            DataSourceConfig::Subgraph { url } => url,
            DataSourceConfig::AptosIndexer { .. } | DataSourceConfig::AptosIndexerApi { .. } => {
                return Err(DataSourcesRegistryBuilderError::Unsupported);
            }
        };

        let dexes = self
            .dexes
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default();

        let mut alms: Vec<Box<dyn AlmDataSource>> = vec![];
        if let Some(sources) = source.alms {
            for (alm, source) in sources.into_iter() {
                let url = match source {
                    DataSourceConfig::Subgraph { url } => url,
                    DataSourceConfig::AptosIndexer { .. }
                    | DataSourceConfig::AptosIndexerApi { .. } => {
                        return Err(DataSourcesRegistryBuilderError::Unsupported);
                    }
                };

                alms.push(match alm {
                    Alm::Steer => Box::new(SteerSubgraphClient::new(url)?),
                });
            }
        }

        match source.amm {
            Amm::UniswapV3 => {
                dexes.processable.concentrated_liquidity.insert(
                    dex.clone(),
                    Box::new(UniswapV3SubgraphClient::new(url.clone(), alms)?),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(UniswapV3PriceableSubgraphClient::new(
                            dex,
                            url,
                            config.supports_get_all_pools_with_tvl,
                            config.pool_id_algorithm,
                            config.fee_unit,
                        )?),
                    );
                }
            }
            Amm::AlgebraIntegral => {
                dexes.processable.concentrated_liquidity.insert(
                    dex.clone(),
                    Box::new(AlgebraIntegralSubgraphClient::new(url.clone(), alms)?),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(AlgebraIntegralPriceableSubgraphClient::new(
                            dex,
                            url,
                            config.supports_get_all_pools_with_tvl,
                            config.pool_id_algorithm,
                            config.fee_unit,
                        )?),
                    );
                }
            }
            Amm::Croc => {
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
                            config.pool_id_algorithm,
                            config.fee_unit,
                        )?),
                    );
                }
            }
            Amm::Curve => {
                dexes.processable.full_range_liquidity.insert(
                    dex.clone(),
                    Box::new(CurveSubgraphClient::new(url.clone())?),
                );
                dexes.base_tokens.insert(
                    dex.clone(),
                    Box::new(CurveBaseTokenSubgraphClient::new(dex, url)?),
                );
            }
            Amm::Carbon => {
                dexes.processable.carbon_liquidity.insert(
                    dex.clone(),
                    Box::new(CarbonSubgraphClient::new(url.clone())?),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(CarbonPriceableSubgraphClient::new(
                            dex,
                            url,
                            config.supports_get_all_pools_with_tvl,
                        )?),
                    );
                }
            }
            Amm::Nuri => {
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
                            config.pool_id_algorithm,
                            config.fee_unit,
                        )?),
                    );
                }
            }
            Amm::Velodrome => {
                dexes.processable.mixed_liquidity.insert(
                    dex.clone(),
                    Box::new(VelodromeSubgraphClient::new(url.clone())?),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(VelodromePriceableSubgraphClient::new(
                            dex,
                            url,
                            config.supports_get_all_pools_with_tvl,
                            config.pool_id_algorithm,
                            config.fee_unit,
                        )?),
                    );
                }
            }
            Amm::PancakeV3 => {
                dexes.processable.concentrated_liquidity.insert(
                    dex.clone(),
                    Box::new(PancakeV3SubgraphClient::new(url.clone(), alms)?),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(PancakeV3PriceableSubgraphClient::new(
                            dex,
                            url,
                            config.supports_get_all_pools_with_tvl,
                            config.pool_id_algorithm,
                            config.fee_unit,
                        )?),
                    );
                }
            }
            Amm::Izumi => {
                dexes.processable.concentrated_liquidity.insert(
                    dex.clone(),
                    Box::new(IzumiSubgraphClient::new(url.clone(), alms)?),
                );
                if let Some(config) = source.priceable {
                    dexes.priceable.insert(
                        dex.clone(),
                        Box::new(IzumiPriceableSubgraphClient::new(
                            dex,
                            url,
                            config.supports_get_all_pools_with_tvl,
                            config.pool_id_algorithm,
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
            DataSourceConfig::Subgraph { url } => url,
            DataSourceConfig::AptosIndexer { .. } | DataSourceConfig::AptosIndexerApi { .. } => {
                return Err(DataSourcesRegistryBuilderError::Unsupported);
            }
        };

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
        self.liquity_v2s
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .insert(
                brand.clone(),
                match source {
                    DataSourceConfig::Subgraph { url } => {
                        Box::new(LiquityV2SubgraphClient::new(url)?)
                    }
                    DataSourceConfig::AptosIndexer { .. }
                    | DataSourceConfig::AptosIndexerApi { .. } => {
                        return Err(DataSourcesRegistryBuilderError::Unsupported);
                    }
                },
            );

        Ok(())
    }

    pub fn with_gmx_v1(
        &mut self,
        chain_type: ChainType,
        chain_id: i32,
        brand: String,
        source: DataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        self.gmx_v1s
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .insert(
                brand.clone(),
                match source {
                    DataSourceConfig::Subgraph { url } => Box::new(GmxV1SubgraphClient::new(url)?),
                    DataSourceConfig::AptosIndexer { .. }
                    | DataSourceConfig::AptosIndexerApi { .. } => {
                        return Err(DataSourcesRegistryBuilderError::Unsupported);
                    }
                },
            );

        Ok(())
    }

    pub async fn with_aave_v3(
        &mut self,
        chain_type: ChainType,
        chain_id: i32,
        brand: String,
        source: DataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        self.aave_v3s
            .entry(chain_type)
            .or_default()
            .entry(chain_id)
            .or_default()
            .insert(
                brand,
                match source {
                    DataSourceConfig::AptosIndexer {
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
                    DataSourceConfig::Subgraph { .. }
                    | DataSourceConfig::AptosIndexerApi { .. } => {
                        return Err(DataSourcesRegistryBuilderError::Unsupported);
                    }
                },
            );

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
            DataSourceConfig::AptosIndexer {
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
            DataSourceConfig::Subgraph { .. } | DataSourceConfig::AptosIndexerApi { .. } => {
                return Err(DataSourcesRegistryBuilderError::Unsupported);
            }
        };

        Ok(())
    }

    pub async fn with_fungible_asset(
        &mut self,
        chain_type: ChainType,
        chain_id: i32,
        source: DataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        let data_source = match source {
            DataSourceConfig::AptosIndexerApi { url, api_token } => {
                Box::new(AptosIndexerApiFungibleAssetsClient::new(url, api_token)?)
            }
            DataSourceConfig::Subgraph { .. } | DataSourceConfig::AptosIndexer { .. } => {
                return Err(DataSourcesRegistryBuilderError::Unsupported);
            }
        };

        self.fungible_assets
            .entry(chain_type)
            .or_default()
            .insert(chain_id, data_source);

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
        }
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
}

pub struct DataSourcesRegistry {
    pub metrom: ByChainTypeAndId<Option<Box<dyn MetromDataSource>>>,
    pub dexes: ByChainTypeAndId<DexesDataSourcesRegistry>,
    pub liquity_v2s: ByChainTypeAndId<HashMap<String, Box<dyn LiquityV2DataSource>>>,
    pub gmx_v1s: ByChainTypeAndId<HashMap<String, Box<dyn GmxV1DataSource>>>,
    pub aave_v3s: ByChainTypeAndId<HashMap<String, Box<dyn AaveV3DataSource>>>,
    pub bridges: ByChainTypeAndId<HashMap<String, Box<dyn BridgeDataSource>>>,
    pub fungible_assets: ByChainTypeAndId<Box<dyn FungibleAssetsDataSource>>,
}

impl DataSourcesRegistry {
    pub fn new(
        metrom: ByChainTypeAndId<Option<Box<dyn MetromDataSource>>>,
        dexes: ByChainTypeAndId<DexesDataSourcesRegistry>,
        liquity_v2s: ByChainTypeAndId<HashMap<String, Box<dyn LiquityV2DataSource>>>,
        gmx_v1s: ByChainTypeAndId<HashMap<String, Box<dyn GmxV1DataSource>>>,
        aave_v3s: ByChainTypeAndId<HashMap<String, Box<dyn AaveV3DataSource>>>,
        bridges: ByChainTypeAndId<HashMap<String, Box<dyn BridgeDataSource>>>,
        fungible_assets: ByChainTypeAndId<Box<dyn FungibleAssetsDataSource>>,
    ) -> Self {
        Self {
            metrom,
            dexes,
            liquity_v2s,
            gmx_v1s,
            aave_v3s,
            bridges,
            fungible_assets,
        }
    }

    pub fn builder() -> DataSourcesRegistryBuilder {
        DataSourcesRegistryBuilder::default()
    }

    pub fn priceable_dexes(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> &HashMap<String, Box<dyn PriceableAmmDataSource>> {
        static EMPTY: LazyLock<HashMap<String, Box<dyn PriceableAmmDataSource>>> =
            LazyLock::new(HashMap::new);

        let by_chain_type = if let Some(by_chain_type) = self.dexes.get(&chain_type) {
            by_chain_type
        } else {
            return &EMPTY;
        };

        if let Some(by_chain_id) = by_chain_type.get(&chain_id) {
            &by_chain_id.priceable
        } else {
            &EMPTY
        }
    }

    pub fn base_token_dexes(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> &HashMap<String, Box<dyn BaseTokenAmmDataSource>> {
        static EMPTY: LazyLock<HashMap<String, Box<dyn BaseTokenAmmDataSource>>> =
            LazyLock::new(HashMap::new);

        let by_chain_type = if let Some(by_chain_type) = self.dexes.get(&chain_type) {
            by_chain_type
        } else {
            return &EMPTY;
        };

        if let Some(by_chain_id) = by_chain_type.get(&chain_id) {
            &by_chain_id.base_tokens
        } else {
            &EMPTY
        }
    }

    pub fn liquity_v2s(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> &HashMap<String, Box<dyn LiquityV2DataSource>> {
        static EMPTY: LazyLock<HashMap<String, Box<dyn LiquityV2DataSource>>> =
            LazyLock::new(HashMap::new);

        let by_chain_type = if let Some(by_chain_type) = self.liquity_v2s.get(&chain_type) {
            by_chain_type
        } else {
            return &EMPTY;
        };

        if let Some(by_chain_id) = by_chain_type.get(&chain_id) {
            by_chain_id
        } else {
            &EMPTY
        }
    }

    pub fn gmx_v1s(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> &HashMap<String, Box<dyn GmxV1DataSource>> {
        static EMPTY: LazyLock<HashMap<String, Box<dyn GmxV1DataSource>>> =
            LazyLock::new(HashMap::new);

        let by_chain_type = if let Some(by_chain_type) = self.gmx_v1s.get(&chain_type) {
            by_chain_type
        } else {
            return &EMPTY;
        };

        if let Some(by_chain_id) = by_chain_type.get(&chain_id) {
            by_chain_id
        } else {
            &EMPTY
        }
    }

    pub fn aave_v3s(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> &HashMap<String, Box<dyn AaveV3DataSource>> {
        static EMPTY: LazyLock<HashMap<String, Box<dyn AaveV3DataSource>>> =
            LazyLock::new(HashMap::new);

        let by_chain_type = if let Some(by_chain_type) = self.aave_v3s.get(&chain_type) {
            by_chain_type
        } else {
            return &EMPTY;
        };

        if let Some(by_chain_id) = by_chain_type.get(&chain_id) {
            by_chain_id
        } else {
            &EMPTY
        }
    }

    pub fn bridges(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> &HashMap<String, Box<dyn BridgeDataSource>> {
        static EMPTY: LazyLock<HashMap<String, Box<dyn BridgeDataSource>>> =
            LazyLock::new(HashMap::new);

        let by_chain_type = if let Some(by_chain_type) = self.bridges.get(&chain_type) {
            by_chain_type
        } else {
            return &EMPTY;
        };

        if let Some(by_chain_id) = by_chain_type.get(&chain_id) {
            by_chain_id
        } else {
            &EMPTY
        }
    }

    pub fn try_get_metrom(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> Result<&dyn MetromDataSource, DataSourcesRegistryError> {
        Ok(self
            .metrom
            .get(&chain_type)
            .ok_or(DataSourcesRegistryError::Metrom)?
            .get(&chain_id)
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
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .get(&chain_id)
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .processable
            .concentrated_liquidity
            .get(dex)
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
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .get(&chain_id)
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .processable
            .full_range_liquidity
            .get(dex)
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
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .get(&chain_id)
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .processable
            .carbon_liquidity
            .get(dex)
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
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .get(&chain_id)
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .processable
            .mixed_liquidity
            .get(dex)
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
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .get(&chain_id)
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .priceable
            .get(dex)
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
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .get(&chain_id)
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .base_tokens
            .get(dex)
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .as_ref())
    }

    pub fn try_get_ticks_enabled_dex(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        dex: &String,
    ) -> Result<&dyn TicksAmmDataSource, DataSourcesRegistryError> {
        let dexes = &self
            .dexes
            .get(&chain_type)
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .get(&chain_id)
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .processable;

        if let Some(out) = dexes.concentrated_liquidity.get(dex) {
            return Ok(out.as_ref());
        }

        if let Some(out) = dexes.carbon_liquidity.get(dex) {
            return Ok(out.as_ref());
        }

        Ok(dexes
            .mixed_liquidity
            .get(dex)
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
}
