use crate::subgraphs::client::{SubgraphClient, SubgraphClientError};

pub struct CarbonSubgraphClient {
    client: SubgraphClient,
}

impl CarbonSubgraphClient {
    pub fn new(url: String) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            client: SubgraphClient::new(url)?,
        })
    }
}

pub struct CarbonPriceableSubgraphClient {
    dex: String,
    client: SubgraphClient,
    supports_get_all_pools_with_tvl: bool,
}

impl CarbonPriceableSubgraphClient {
    pub fn new(
        dex: String,
        url: String,
        supports_get_all_pools_with_tvl: bool,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            dex,
            client: SubgraphClient::new(url)?,
            supports_get_all_pools_with_tvl,
        })
    }
}

mod priceable;
mod processable;
mod ticks;
