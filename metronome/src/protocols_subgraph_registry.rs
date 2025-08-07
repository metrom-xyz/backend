use std::collections::HashMap;

use anyhow::Context;
use metrom_commons::{
    subgraphs::{
        amms::{
            CarbonLiquidityProcessingAmmSubgraphClient,
            ConcentratedLiquidityProcessingAmmSubgraphClient,
            FullRangeLiquidityProcessingAmmSubgraphClient,
            MixedLiquidityProcessingAmmSubgraphClient,
            algebra_integral::AlgebraIntegralSubgraphClient, carbon::CarbonSubgraphClient,
            croc::CrocSubgraphClient, curve::CurveSubgraphClient, nuri::NuriSubgraphClient,
            pancake_v3::PancakeV3SubgraphClient, uniswap_v3::UniswapV3SubgraphClient,
            velodrome::VelodromeSubgraphClient,
        },
        gmx_v1::GmxV1SubgraphClient,
        liquity_v2::LiquityV2SubgraphClient,
    },
    types::amm::Amm,
};

use crate::constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

#[derive(Default)]
pub struct ProtocolsSubgraphRegistry {
    concentrated_liquidities:
        HashMap<String, Box<dyn ConcentratedLiquidityProcessingAmmSubgraphClient>>,
    full_range_liquidities: HashMap<String, Box<dyn FullRangeLiquidityProcessingAmmSubgraphClient>>,
    carbon_liquidities: HashMap<String, Box<dyn CarbonLiquidityProcessingAmmSubgraphClient>>,
    mixed_liquidities: HashMap<String, Box<dyn MixedLiquidityProcessingAmmSubgraphClient>>,
    liquity_v2s: HashMap<String, LiquityV2SubgraphClient>,
    gmx_v1s: HashMap<String, GmxV1SubgraphClient>,
}

impl ProtocolsSubgraphRegistry {
    pub fn add_amm(&mut self, dex: String, amm: Amm, url: String) -> anyhow::Result<()> {
        match amm {
            Amm::UniswapV3 => {
                self.concentrated_liquidities.insert(
                    dex.clone(),
                    Box::new(UniswapV3SubgraphClient::new(
                        dex,
                        url,
                        SUBGRAPH_TIMEOUT,
                        SUBGRAPH_MAX_RPS,
                        SUBGRAPH_PAGE_SIZE,
                    )?),
                );
            }
            Amm::AlgebraIntegral => {
                self.concentrated_liquidities.insert(
                    dex.clone(),
                    Box::new(AlgebraIntegralSubgraphClient::new(
                        dex,
                        url,
                        SUBGRAPH_TIMEOUT,
                        SUBGRAPH_MAX_RPS,
                        SUBGRAPH_PAGE_SIZE,
                    )?),
                );
            }
            Amm::Croc => {
                self.concentrated_liquidities.insert(
                    dex.clone(),
                    Box::new(CrocSubgraphClient::new(
                        dex,
                        url,
                        SUBGRAPH_TIMEOUT,
                        SUBGRAPH_MAX_RPS,
                        SUBGRAPH_PAGE_SIZE,
                    )?),
                );
            }
            Amm::Curve => {
                self.full_range_liquidities.insert(
                    dex.clone(),
                    Box::new(CurveSubgraphClient::new(
                        url,
                        SUBGRAPH_TIMEOUT,
                        SUBGRAPH_MAX_RPS,
                        SUBGRAPH_PAGE_SIZE,
                    )?),
                );
            }
            Amm::Carbon => {
                self.carbon_liquidities.insert(
                    dex.clone(),
                    Box::new(CarbonSubgraphClient::new(
                        dex,
                        url,
                        SUBGRAPH_TIMEOUT,
                        SUBGRAPH_MAX_RPS,
                        SUBGRAPH_PAGE_SIZE,
                    )?),
                );
            }
            Amm::Nuri => {
                self.mixed_liquidities.insert(
                    dex.clone(),
                    Box::new(NuriSubgraphClient::new(
                        dex,
                        url,
                        SUBGRAPH_TIMEOUT,
                        SUBGRAPH_MAX_RPS,
                        SUBGRAPH_PAGE_SIZE,
                    )?),
                );
            }
            Amm::Velodrome => {
                self.mixed_liquidities.insert(
                    dex.clone(),
                    Box::new(VelodromeSubgraphClient::new(
                        dex,
                        url,
                        SUBGRAPH_TIMEOUT,
                        SUBGRAPH_MAX_RPS,
                        SUBGRAPH_PAGE_SIZE,
                    )?),
                );
            }
            Amm::PancakeV3 => {
                self.concentrated_liquidities.insert(
                    dex.clone(),
                    Box::new(PancakeV3SubgraphClient::new(
                        dex,
                        url,
                        SUBGRAPH_TIMEOUT,
                        SUBGRAPH_MAX_RPS,
                        SUBGRAPH_PAGE_SIZE,
                    )?),
                );
            }
        };

        Ok(())
    }

    pub fn add_liquity_v2(&mut self, brand: String, url: String) -> anyhow::Result<()> {
        self.liquity_v2s.insert(
            brand.clone(),
            LiquityV2SubgraphClient::new(
                brand,
                url,
                SUBGRAPH_TIMEOUT,
                SUBGRAPH_MAX_RPS,
                SUBGRAPH_PAGE_SIZE,
            )?,
        );

        Ok(())
    }

    pub fn add_gmx_v1(&mut self, brand: String, url: String) -> anyhow::Result<()> {
        self.gmx_v1s.insert(
            brand.clone(),
            GmxV1SubgraphClient::new(
                brand,
                url,
                SUBGRAPH_TIMEOUT,
                SUBGRAPH_MAX_RPS,
                SUBGRAPH_PAGE_SIZE,
            )?,
        );

        Ok(())
    }

    pub fn try_get_concentrated_liquidity(
        &self,
        dex: &String,
    ) -> anyhow::Result<&dyn ConcentratedLiquidityProcessingAmmSubgraphClient> {
        Ok(self
            .concentrated_liquidities
            .get(dex)
            .with_context(|| format!("No concentrated liquidity dex {dex} in the registry"))?
            .as_ref())
    }

    pub fn try_get_full_range_liquidity(
        &self,
        dex: &String,
    ) -> anyhow::Result<&dyn FullRangeLiquidityProcessingAmmSubgraphClient> {
        Ok(self
            .full_range_liquidities
            .get(dex)
            .with_context(|| format!("No full range dex {dex} in the registry"))?
            .as_ref())
    }

    pub fn try_get_carbon_liquidity(
        &self,
        dex: &String,
    ) -> anyhow::Result<&dyn CarbonLiquidityProcessingAmmSubgraphClient> {
        Ok(self
            .carbon_liquidities
            .get(dex)
            .with_context(|| format!("No Carbon dex {dex} in the registry"))?
            .as_ref())
    }

    pub fn try_get_mixed_liquidity(
        &self,
        dex: &String,
    ) -> anyhow::Result<&dyn MixedLiquidityProcessingAmmSubgraphClient> {
        Ok(self
            .mixed_liquidities
            .get(dex)
            .with_context(|| format!("No mixed dex {dex} in the registry"))?
            .as_ref())
    }

    pub fn try_get_liquity_v2(&self, brand: String) -> anyhow::Result<&LiquityV2SubgraphClient> {
        self.liquity_v2s
            .get(&brand)
            .with_context(|| format!("No Liquity v2 brand {brand} in the registry"))
    }

    pub fn try_get_gmx_v1(&self, brand: String) -> anyhow::Result<&GmxV1SubgraphClient> {
        self.gmx_v1s
            .get(&brand)
            .with_context(|| format!("No GMX v1 brand {brand} in the registry"))
    }
}
