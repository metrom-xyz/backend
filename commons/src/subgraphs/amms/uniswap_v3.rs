use std::time::Duration;

use crate::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    types::amm_pool_id_algorithm::AmmPoolIdAlgorithm,
};

use super::AmmSubgraphClient;

pub struct UniswapV3SubgraphClient {
    dex: String,
    client: SubgraphClient,
    page_size: usize,
}

impl UniswapV3SubgraphClient {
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

impl AmmSubgraphClient for UniswapV3SubgraphClient {
    fn dex(&self) -> String {
        self.dex.clone()
    }

    fn client(&self) -> &SubgraphClient {
        &self.client
    }
}

pub struct UniswapV3PricingSubgraphClient {
    dex: String,
    supports_get_all_pools_with_tvl: bool,
    pool_id_algorithm: Option<AmmPoolIdAlgorithm>,
    fee_unit: Option<u32>,
    client: SubgraphClient,
    page_size: usize,
}

impl UniswapV3PricingSubgraphClient {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        dex: String,
        url: String,
        supports_get_all_pools_with_tvl: bool,
        pool_id_algorithm: Option<AmmPoolIdAlgorithm>,
        fee_unit: Option<u32>,
        timeout: Duration,
        max_rps: u32,
        page_size: usize,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            dex,
            supports_get_all_pools_with_tvl,
            pool_id_algorithm,
            fee_unit,
            client: SubgraphClient::new(url, timeout, max_rps)?,
            page_size,
        })
    }
}

impl AmmSubgraphClient for UniswapV3PricingSubgraphClient {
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
