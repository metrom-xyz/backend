use std::collections::HashMap;

use anyhow::Context;
use metrom_commons::{
    subgraphs::{
        amms::{
            algebra_integral::AlgebraIntegralSubgraphClient, croc::CrocSubgraphClient,
            curve::main::CurveSubgraphClient, uniswap_v3::UniswapV3SubgraphClient,
            ConcentratedAmmSubgraphClient, FullRangeAmmSubgraphClient,
        },
        liquity_v2::LiquityV2SubgraphClient,
    },
    types::amm::Amm,
};

use crate::constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

#[derive(Default)]
pub struct ProtocolsSubgraphRegistry {
    concentrated_amms: HashMap<String, Box<dyn ConcentratedAmmSubgraphClient>>,
    full_range_amms: HashMap<String, Box<dyn FullRangeAmmSubgraphClient>>,
    liquity_v2s: HashMap<String, LiquityV2SubgraphClient>,
}

impl ProtocolsSubgraphRegistry {
    pub fn add_amm(&mut self, dex: String, amm: Amm, url: String) -> anyhow::Result<()> {
        match amm {
            Amm::UniswapV3 => {
                self.concentrated_amms.insert(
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
                self.concentrated_amms.insert(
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
            Amm::Curve => {
                self.full_range_amms.insert(
                    dex.clone(),
                    Box::new(CurveSubgraphClient::new(
                        url,
                        SUBGRAPH_TIMEOUT,
                        SUBGRAPH_MAX_RPS,
                        SUBGRAPH_PAGE_SIZE,
                    )?),
                );
            }
            Amm::Croc => {
                self.concentrated_amms.insert(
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
            amm => {
                anyhow::bail!("AMM {amm} is not yet supported")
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

    pub fn try_get_concentrated_amm(
        &self,
        dex: String,
    ) -> anyhow::Result<&dyn ConcentratedAmmSubgraphClient> {
        Ok(self
            .concentrated_amms
            .get(&dex)
            .with_context(|| format!("No concentrated liquidity AMM dex {dex} in the registry"))?
            .as_ref())
    }

    pub fn try_get_full_range_amm(
        &self,
        dex: String,
    ) -> anyhow::Result<&dyn FullRangeAmmSubgraphClient> {
        Ok(self
            .full_range_amms
            .get(&dex)
            .with_context(|| format!("No full range liquidity AMM dex {dex} in the registry"))?
            .as_ref())
    }

    pub fn try_get_liquity_v2(&self, brand: String) -> anyhow::Result<&LiquityV2SubgraphClient> {
        self.liquity_v2s
            .get(&brand)
            .with_context(|| format!("No Liquity v2 brand {brand} in the registry"))
    }
}
