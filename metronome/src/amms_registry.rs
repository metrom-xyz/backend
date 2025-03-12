use std::collections::HashMap;

use alloy::primitives::Address;
use metrom_commons::{clients::subgraph::SubgraphClientError, types::amm::Amm};
use thiserror::Error;

use crate::subgraph::amms::{
    concentrated_liquidity::ConcentratedLiquidityAmmSubgraphClient,
    stableswap::StableSwapLiquidityAmmSubgraphClient, AmmSubgraph,
};

#[derive(Error, Debug)]
pub enum AmmsRegistryError {
    #[error("The dex {0} given for the client is invalid")]
    InvalidDex(String),
    #[error("The AMM {0} given for the client is invalid")]
    InvalidAmm(Amm),
}

pub struct AmmInfo {
    pub subgraph_client: Box<dyn AmmSubgraph>,
    pub staking_contracts: Vec<Address>,
}

#[derive(Default)]
pub struct AmmsRegistry {
    inner: HashMap<String, HashMap<Amm, AmmInfo>>,
}

impl AmmsRegistry {
    pub fn add(
        &mut self,
        dex: String,
        amm: Amm,
        url: String,
        staking_contracts: Vec<Address>,
    ) -> Result<(), SubgraphClientError> {
        self.inner.entry(dex.clone()).or_default().insert(
            amm,
            AmmInfo {
                subgraph_client: match amm {
                    Amm::ConcentratedLiquidityV3 => {
                        Box::new(ConcentratedLiquidityAmmSubgraphClient::new(dex, amm, url)?)
                    }
                    Amm::StableSwap => {
                        Box::new(StableSwapLiquidityAmmSubgraphClient::new(dex, amm, url)?)
                    }
                    Amm::Croc | Amm::Curve => {
                        panic!("Croc and Curve are not yet supported, add support")
                    }
                },
                staking_contracts,
            },
        );

        Ok(())
    }

    pub fn try_get(&self, dex: String, amm: Amm) -> Result<&AmmInfo, AmmsRegistryError> {
        self.inner
            .get(&dex)
            .ok_or(AmmsRegistryError::InvalidDex(dex.clone()))?
            .get(&amm)
            .ok_or(AmmsRegistryError::InvalidAmm(amm))
    }
}
