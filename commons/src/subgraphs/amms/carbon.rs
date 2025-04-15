use std::time::Duration;

use crate::clients::subgraph::{SubgraphClient, SubgraphClientError};

use super::AmmSubgraphClient;

pub struct CarbonSubgraphClient {
    dex: String,
    client: SubgraphClient,
    page_size: usize,
}

impl CarbonSubgraphClient {
    pub fn new(
        dex: String,
        url: String,
        timeout: Duration,
        max_rps: u32,
        page_size: usize,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            dex,
            client: SubgraphClient::new(url, timeout, max_rps)?,
            page_size,
        })
    }
}

impl AmmSubgraphClient for CarbonSubgraphClient {
    fn dex(&self) -> String {
        self.dex.clone()
    }

    fn client(&self) -> &SubgraphClient {
        &self.client
    }
}

pub struct CarbonPricingSubgraphClient {
    dex: String,
    client: SubgraphClient,
    supports_get_all_pools_with_tvl: bool,
    page_size: usize,
}

impl CarbonPricingSubgraphClient {
    pub fn new(
        dex: String,
        url: String,
        supports_get_all_pools_with_tvl: bool,
        timeout: Duration,
        max_rps: u32,
        page_size: usize,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            dex,
            client: SubgraphClient::new(url, timeout, max_rps)?,
            supports_get_all_pools_with_tvl,
            page_size,
        })
    }
}

impl AmmSubgraphClient for CarbonPricingSubgraphClient {
    fn dex(&self) -> String {
        self.dex.clone()
    }

    fn client(&self) -> &SubgraphClient {
        &self.client
    }
}

mod processing;
mod pricing;
mod ticks;
