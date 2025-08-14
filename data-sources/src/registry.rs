use std::collections::{HashMap, hash_map::Iter};

use metrom_commons::{
    db::DbConnectError,
    types::{amm::Amm, amm_pool_id_algorithm::AmmPoolIdAlgorithm},
};
use serde::Deserialize;
use thiserror::Error;

use crate::{
    aptos_indexers::metrom::MetromAptosIndexerClient,
    subgraphs::{
        amms::{
            algebra_integral::{
                AlgebraIntegralPriceableSubgraphClient, AlgebraIntegralSubgraphClient,
            },
            carbon::{CarbonPriceableSubgraphClient, CarbonSubgraphClient},
            croc::{CrocPriceableSubgraphClient, CrocSubgraphClient},
            curve::{CurveBaseTokenSubgraphClient, CurveSubgraphClient},
            nuri::{NuriPriceableSubgraphClient, NuriSubgraphClient},
            pancake_v3::{PancakeV3PriceableSubgraphClient, PancakeV3SubgraphClient},
            uniswap_v3::{UniswapV3PriceableSubgraphClient, UniswapV3SubgraphClient},
            velodrome::{VelodromePriceableSubgraphClient, VelodromeSubgraphClient},
        },
        client::SubgraphClientError,
        gmx_v1::GmxV1SubgraphClient,
        liquity_v2::LiquityV2SubgraphClient,
        metrom::MetromSubgraphClient,
    },
    traits::{
        amm::{
            BaseTokenAmmDataSource, CarbonLiquidityProcessableAmmDataSource,
            ConcentratedLiquidityProcessableAmmDataSource,
            FullRangeLiquidityProcessableAmmDataSource, MixedLiquidityProcessableAmmDataSource,
            PriceableAmmDataSource, TicksAmmDataSource,
        },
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
}

#[derive(Deserialize)]
#[serde(tag = "type")]
#[serde(rename_all = "kebab-case")]
pub struct PriceableDexDataSourceConfig {
    pub supports_get_all_pools_with_tvl: bool,
    pub fee_unit: Option<u32>,
    pub pool_id_algorithm: Option<AmmPoolIdAlgorithm>,
}

#[derive(Deserialize)]
#[serde(tag = "type")]
#[serde(rename_all = "kebab-case")]
pub struct DexDataSourceConfig {
    pub amm: Amm,
    #[serde[flatten]]
    pub source: DataSourceConfig,
    #[serde[flatten]]
    pub priceable: Option<PriceableDexDataSourceConfig>,
}

#[derive(Error, Debug)]
pub enum DataSourcesRegistryBuilderError {
    #[error("Unsupported data source type")]
    Unsupported,
    #[error("Could not build subgraph client")]
    SubgraphClient(#[from] SubgraphClientError),
    #[error("Could not build DB client")]
    Db(#[from] DbConnectError),
}

#[derive(Default)]
pub struct DataSourcesRegistryBuilder {
    metrom: Option<Box<dyn MetromDataSource>>,
    dexes: DexesDataSourcesRegistry,
    liquity_v2s: HashMap<String, Box<dyn LiquityV2DataSource>>,
    gmx_v1s: HashMap<String, Box<dyn GmxV1DataSource>>,
}

impl DataSourcesRegistryBuilder {
    pub async fn with_metrom(
        &mut self,
        chain_id: i32,
        source: DataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        self.metrom = match source {
            DataSourceConfig::Subgraph { url } => Some(Box::new(MetromSubgraphClient::new(url)?)),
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
        };
        Ok(())
    }

    pub fn with_dex(
        &mut self,
        dex: String,
        source: DexDataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        let url = match source.source {
            DataSourceConfig::Subgraph { url } => url,
            _ => {
                return Err(DataSourcesRegistryBuilderError::Unsupported);
            }
        };

        match source.amm {
            Amm::UniswapV3 => {
                self.dexes.processable.concentrated_liquidity.insert(
                    dex.clone(),
                    Box::new(UniswapV3SubgraphClient::new(url.clone())?),
                );
                if let Some(config) = source.priceable {
                    self.dexes.priceable.insert(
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
                self.dexes.processable.concentrated_liquidity.insert(
                    dex.clone(),
                    Box::new(AlgebraIntegralSubgraphClient::new(url.clone())?),
                );
                if let Some(config) = source.priceable {
                    self.dexes.priceable.insert(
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
                self.dexes
                    .processable
                    .concentrated_liquidity
                    .insert(dex.clone(), Box::new(CrocSubgraphClient::new(url.clone())?));
                if let Some(config) = source.priceable {
                    self.dexes.priceable.insert(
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
                self.dexes.processable.full_range_liquidity.insert(
                    dex.clone(),
                    Box::new(CurveSubgraphClient::new(url.clone())?),
                );
                self.dexes.base_tokens.insert(
                    dex.clone(),
                    Box::new(CurveBaseTokenSubgraphClient::new(dex, url)?),
                );
            }
            Amm::Carbon => {
                self.dexes.processable.carbon_liquidity.insert(
                    dex.clone(),
                    Box::new(CarbonSubgraphClient::new(url.clone())?),
                );
                if let Some(config) = source.priceable {
                    self.dexes.priceable.insert(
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
                self.dexes
                    .processable
                    .mixed_liquidity
                    .insert(dex.clone(), Box::new(NuriSubgraphClient::new(url.clone())?));
                if let Some(config) = source.priceable {
                    self.dexes.priceable.insert(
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
                self.dexes.processable.mixed_liquidity.insert(
                    dex.clone(),
                    Box::new(VelodromeSubgraphClient::new(url.clone())?),
                );
                if let Some(config) = source.priceable {
                    self.dexes.priceable.insert(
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
                self.dexes.processable.concentrated_liquidity.insert(
                    dex.clone(),
                    Box::new(PancakeV3SubgraphClient::new(url.clone())?),
                );
                if let Some(config) = source.priceable {
                    self.dexes.priceable.insert(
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
        };

        Ok(())
    }

    pub fn with_liquity_v2(
        &mut self,
        brand: String,
        source: DataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        self.liquity_v2s.insert(
            brand.clone(),
            match source {
                DataSourceConfig::Subgraph { url } => Box::new(LiquityV2SubgraphClient::new(url)?),
                _ => {
                    return Err(DataSourcesRegistryBuilderError::Unsupported);
                }
            },
        );

        Ok(())
    }

    pub fn with_gmx_v1(
        &mut self,
        brand: String,
        source: DataSourceConfig,
    ) -> Result<(), DataSourcesRegistryBuilderError> {
        self.gmx_v1s.insert(
            brand.clone(),
            match source {
                DataSourceConfig::Subgraph { url } => Box::new(GmxV1SubgraphClient::new(url)?),
                _ => {
                    return Err(DataSourcesRegistryBuilderError::Unsupported);
                }
            },
        );

        Ok(())
    }

    pub fn build(self) -> DataSourcesRegistry {
        DataSourcesRegistry {
            metrom: self.metrom,
            dexes: self.dexes,
            liquity_v2s: self.liquity_v2s,
            gmx_v1s: self.gmx_v1s,
        }
    }
}

#[derive(Error, Debug)]
pub enum DataSourcesRegistryError {
    #[error("No Metrom data source in the registry")]
    Metrom,
    #[error("No {0} dex data source with specified type is in the registry")]
    Dex(String),
    #[error("No {0} Liquity v2 data source is in the registry")]
    LiquityV2(String),
    #[error("No {0} GMX v1 data source is in the registry")]
    GmxV1(String),
}

#[derive(Default)]
pub struct ProcessableDexesDataSourcesRegistry {
    concentrated_liquidity: HashMap<String, Box<dyn ConcentratedLiquidityProcessableAmmDataSource>>,
    full_range_liquidity: HashMap<String, Box<dyn FullRangeLiquidityProcessableAmmDataSource>>,
    carbon_liquidity: HashMap<String, Box<dyn CarbonLiquidityProcessableAmmDataSource>>,
    mixed_liquidity: HashMap<String, Box<dyn MixedLiquidityProcessableAmmDataSource>>,
}

#[derive(Default)]
pub struct DexesDataSourcesRegistry {
    processable: ProcessableDexesDataSourcesRegistry,
    priceable: HashMap<String, Box<dyn PriceableAmmDataSource>>,
    base_tokens: HashMap<String, Box<dyn BaseTokenAmmDataSource>>,
}

pub struct DataSourcesRegistry {
    metrom: Option<Box<dyn MetromDataSource>>,
    dexes: DexesDataSourcesRegistry,
    liquity_v2s: HashMap<String, Box<dyn LiquityV2DataSource>>,
    gmx_v1s: HashMap<String, Box<dyn GmxV1DataSource>>,
}

impl DataSourcesRegistry {
    pub fn builder() -> DataSourcesRegistryBuilder {
        DataSourcesRegistryBuilder::default()
    }

    pub fn iter_priceable_dexes(&self) -> Iter<'_, String, Box<dyn PriceableAmmDataSource>> {
        self.dexes.priceable.iter()
    }

    pub fn iter_base_token_dexes(&self) -> Iter<'_, String, Box<dyn BaseTokenAmmDataSource>> {
        self.dexes.base_tokens.iter()
    }

    pub fn iter_liquity_v2s(&self) -> Iter<'_, String, Box<dyn LiquityV2DataSource>> {
        self.liquity_v2s.iter()
    }

    pub fn iter_gmx_v1s(&self) -> Iter<'_, String, Box<dyn GmxV1DataSource>> {
        self.gmx_v1s.iter()
    }

    pub fn try_get_metrom(&self) -> Result<&dyn MetromDataSource, DataSourcesRegistryError> {
        Ok(self
            .metrom
            .as_ref()
            .ok_or(DataSourcesRegistryError::Metrom)?
            .as_ref())
    }

    pub fn try_get_concentrated_liquidity_processable_dex(
        &self,
        dex: &String,
    ) -> Result<&dyn ConcentratedLiquidityProcessableAmmDataSource, DataSourcesRegistryError> {
        Ok(self
            .dexes
            .processable
            .concentrated_liquidity
            .get(dex)
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .as_ref())
    }

    pub fn try_get_full_range_liquidity_processable_dex(
        &self,
        dex: &String,
    ) -> Result<&dyn FullRangeLiquidityProcessableAmmDataSource, DataSourcesRegistryError> {
        Ok(self
            .dexes
            .processable
            .full_range_liquidity
            .get(dex)
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .as_ref())
    }

    pub fn try_get_carbon_liquidity_processable_dex(
        &self,
        dex: &String,
    ) -> Result<&dyn CarbonLiquidityProcessableAmmDataSource, DataSourcesRegistryError> {
        Ok(self
            .dexes
            .processable
            .carbon_liquidity
            .get(dex)
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .as_ref())
    }

    pub fn try_get_mixed_liquidity_processable_dex(
        &self,
        dex: &String,
    ) -> Result<&dyn MixedLiquidityProcessableAmmDataSource, DataSourcesRegistryError> {
        Ok(self
            .dexes
            .processable
            .mixed_liquidity
            .get(dex)
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .as_ref())
    }

    pub fn try_get_priceable_dex(
        &self,
        dex: &String,
    ) -> Result<&dyn PriceableAmmDataSource, DataSourcesRegistryError> {
        Ok(self
            .dexes
            .priceable
            .get(dex)
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .as_ref())
    }

    pub fn try_get_base_token_dex(
        &self,
        dex: &String,
    ) -> Result<&dyn BaseTokenAmmDataSource, DataSourcesRegistryError> {
        Ok(self
            .dexes
            .base_tokens
            .get(dex)
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .as_ref())
    }

    pub fn try_get_ticks_enabled_dex(
        &self,
        dex: &String,
    ) -> Result<&dyn TicksAmmDataSource, DataSourcesRegistryError> {
        if let Some(out) = self.dexes.processable.concentrated_liquidity.get(dex) {
            return Ok(out.as_ref());
        }

        if let Some(out) = self.dexes.processable.carbon_liquidity.get(dex) {
            return Ok(out.as_ref());
        }

        Ok(self
            .dexes
            .processable
            .mixed_liquidity
            .get(dex)
            .ok_or(DataSourcesRegistryError::Dex(dex.clone()))?
            .as_ref())
    }

    pub fn try_get_liquity_v2(
        &self,
        brand: String,
    ) -> Result<&dyn LiquityV2DataSource, DataSourcesRegistryError> {
        Ok(self
            .liquity_v2s
            .get(&brand)
            .ok_or(DataSourcesRegistryError::LiquityV2(brand.clone()))?
            .as_ref())
    }

    pub fn try_get_gmx_v1(
        &self,
        brand: String,
    ) -> Result<&dyn GmxV1DataSource, DataSourcesRegistryError> {
        Ok(self
            .gmx_v1s
            .get(&brand)
            .ok_or(DataSourcesRegistryError::GmxV1(brand.clone()))?
            .as_ref())
    }
}
