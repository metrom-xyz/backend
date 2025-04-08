use std::collections::HashMap;

use anyhow::Context;
use metrom_commons::{
    subgraphs::{
        amms::{
            algebra_integral::AlgebraIntegralSubgraphClient, carbon::CarbonSubgraphClient,
            croc::CrocSubgraphClient, curve::CurveSubgraphClient,
            uniswap_v3::UniswapV3SubgraphClient,
        },
        liquity_v2::LiquityV2SubgraphClient,
    },
    types::amm::Amm,
};

use crate::constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

#[derive(Default)]
pub struct ProtocolsSubgraphRegistry {
    uniswap_v3s: HashMap<String, UniswapV3SubgraphClient>,
    algebra_integrals: HashMap<String, AlgebraIntegralSubgraphClient>,
    crocs: HashMap<String, CrocSubgraphClient>,
    curves: HashMap<String, CurveSubgraphClient>,
    carbons: HashMap<String, CarbonSubgraphClient>,
    liquity_v2s: HashMap<String, LiquityV2SubgraphClient>,
}

impl ProtocolsSubgraphRegistry {
    pub fn add_amm(&mut self, dex: String, amm: Amm, url: String) -> anyhow::Result<()> {
        match amm {
            Amm::UniswapV3 => {
                self.uniswap_v3s.insert(
                    dex.clone(),
                    UniswapV3SubgraphClient::new(
                        dex,
                        url,
                        SUBGRAPH_TIMEOUT,
                        SUBGRAPH_MAX_RPS,
                        SUBGRAPH_PAGE_SIZE,
                    )?,
                );
            }
            Amm::AlgebraIntegral => {
                self.algebra_integrals.insert(
                    dex.clone(),
                    AlgebraIntegralSubgraphClient::new(
                        dex,
                        url,
                        SUBGRAPH_TIMEOUT,
                        SUBGRAPH_MAX_RPS,
                        SUBGRAPH_PAGE_SIZE,
                    )?,
                );
            }
            Amm::Croc => {
                self.crocs.insert(
                    dex.clone(),
                    CrocSubgraphClient::new(
                        dex,
                        url,
                        SUBGRAPH_TIMEOUT,
                        SUBGRAPH_MAX_RPS,
                        SUBGRAPH_PAGE_SIZE,
                    )?,
                );
            }
            Amm::Curve => {
                self.curves.insert(
                    dex.clone(),
                    CurveSubgraphClient::new(
                        url,
                        SUBGRAPH_TIMEOUT,
                        SUBGRAPH_MAX_RPS,
                        SUBGRAPH_PAGE_SIZE,
                    )?,
                );
            }
            Amm::Carbon => {
                self.carbons.insert(
                    dex.clone(),
                    CarbonSubgraphClient::new(
                        dex,
                        url,
                        SUBGRAPH_TIMEOUT,
                        SUBGRAPH_MAX_RPS,
                        SUBGRAPH_PAGE_SIZE,
                    )?,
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

    pub fn try_get_uniswap_v3(&self, dex: String) -> anyhow::Result<&UniswapV3SubgraphClient> {
        Ok(self
            .uniswap_v3s
            .get(&dex)
            .with_context(|| format!("No Uniswap v3 dex {dex} in the registry"))?)
    }

    pub fn try_get_algebra_integral(
        &self,
        dex: String,
    ) -> anyhow::Result<&AlgebraIntegralSubgraphClient> {
        Ok(self
            .algebra_integrals
            .get(&dex)
            .with_context(|| format!("No Uniswap v3 dex {dex} in the registry"))?)
    }

    pub fn try_get_croc(&self, dex: String) -> anyhow::Result<&CrocSubgraphClient> {
        Ok(self
            .crocs
            .get(&dex)
            .with_context(|| format!("No Croc dex {dex} in the registry"))?)
    }

    pub fn try_get_curve(&self, dex: String) -> anyhow::Result<&CurveSubgraphClient> {
        Ok(self
            .curves
            .get(&dex)
            .with_context(|| format!("No Curve dex {dex} in the registry"))?)
    }

    pub fn try_get_carbon(&self, dex: String) -> anyhow::Result<&CarbonSubgraphClient> {
        Ok(self
            .carbons
            .get(&dex)
            .with_context(|| format!("No Carbon dex {dex} in the registry"))?)
    }

    pub fn try_get_liquity_v2(&self, brand: String) -> anyhow::Result<&LiquityV2SubgraphClient> {
        self.liquity_v2s
            .get(&brand)
            .with_context(|| format!("No Liquity v2 brand {brand} in the registry"))
    }
}
