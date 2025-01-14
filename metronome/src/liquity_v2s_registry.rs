use alloy::primitives::map::HashMap;
use metrom_commons::clients::subgraph::SubgraphClientError;
use thiserror::Error;

use crate::subgraph::liquity_v2::LiquityV2SubgraphClient;

#[derive(Error, Debug)]
pub enum LiquityV2sRegistryError {
    #[error("The brand {0} given for the client is invalid")]
    InvalidBrand(String),
}

pub struct LiquityV2Info {
    pub subgraph_client: LiquityV2SubgraphClient,
}

#[derive(Default)]
pub struct LiquityV2sRegistry {
    inner: HashMap<String, LiquityV2Info>,
}

impl LiquityV2sRegistry {
    pub fn add(&mut self, brand: String, url: String) -> Result<(), SubgraphClientError> {
        self.inner.insert(
            brand.clone(),
            LiquityV2Info {
                subgraph_client: LiquityV2SubgraphClient::new(url)?,
            },
        );

        Ok(())
    }

    pub fn try_get(&self, brand: String) -> Result<&LiquityV2Info, LiquityV2sRegistryError> {
        self.inner
            .get(&brand)
            .ok_or(LiquityV2sRegistryError::InvalidBrand(brand))
    }
}
