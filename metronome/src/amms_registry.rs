use std::collections::HashMap;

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

#[derive(Default)]
pub struct AmmsRegistry {
    inner: HashMap<String, HashMap<Amm, Box<dyn AmmSubgraph>>>,
}

impl AmmsRegistry {
    pub fn add(&mut self, dex: String, amm: Amm, url: String) -> Result<(), SubgraphClientError> {
        self.inner.entry(dex.clone()).or_default().insert(
            amm,
            match amm {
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
        );

        Ok(())
    }

    pub fn try_get(&self, dex: String, amm: Amm) -> Result<&dyn AmmSubgraph, AmmsRegistryError> {
        self.inner
            .get(&dex)
            .ok_or(AmmsRegistryError::InvalidDex(dex.clone()))?
            .get(&amm)
            .map(|client| &**client)
            .ok_or(AmmsRegistryError::InvalidAmm(amm))
    }
}
