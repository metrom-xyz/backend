use alloy::primitives::map::HashMap;
use metrom_commons::{
    clients::subgraph::SubgraphClientError, types::stablecoin::StablecoinProtocol,
};
use thiserror::Error;

use crate::subgraph::{
    stablecoins::liquity_v2::LiquityV2StablecoinSubgraphClient, StablecoinSubgraph,
};

#[derive(Error, Debug)]
pub enum StablecoinsRegistryError {
    #[error("The brand {0} given for the client is invalid")]
    InvalidBrand(String),
    #[error("The stablecoin protocol {0} given for the client is invalid")]
    InvalidProtocol(StablecoinProtocol),
}

pub struct StablecoinInfo {
    pub subgraph_client: Box<dyn StablecoinSubgraph>,
}

#[derive(Default)]
pub struct StablecoinsRegistry {
    inner: HashMap<String, HashMap<StablecoinProtocol, StablecoinInfo>>,
}

impl StablecoinsRegistry {
    pub fn add(
        &mut self,
        brand: String,
        protocol: StablecoinProtocol,
        url: String,
    ) -> Result<(), SubgraphClientError> {
        self.inner.entry(brand.clone()).or_default().insert(
            protocol,
            StablecoinInfo {
                subgraph_client: match protocol {
                    StablecoinProtocol::LiquityV2 => {
                        Box::new(LiquityV2StablecoinSubgraphClient::new(url)?)
                    }
                },
            },
        );

        Ok(())
    }

    pub fn try_get(
        &self,
        brand: String,
        protocol: StablecoinProtocol,
    ) -> Result<&StablecoinInfo, StablecoinsRegistryError> {
        self.inner
            .get(&brand)
            .ok_or(StablecoinsRegistryError::InvalidBrand(brand))?
            .get(&protocol)
            .ok_or(StablecoinsRegistryError::InvalidProtocol(protocol))
    }
}
