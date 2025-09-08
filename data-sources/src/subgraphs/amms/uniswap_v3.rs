use metrom_commons::types::amm_pool_id_algorithm::AmmPoolIdAlgorithm;

use crate::{
    subgraphs::client::{SubgraphClient, SubgraphClientError},
    traits::alm::AlmDataSource,
};

pub struct UniswapV3SubgraphClient {
    client: SubgraphClient,
    alms: Vec<Box<dyn AlmDataSource>>,
}

impl UniswapV3SubgraphClient {
    pub fn new(
        url: String,
        alms: Vec<Box<dyn AlmDataSource>>,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            client: SubgraphClient::new(url)?,
            alms,
        })
    }
}

pub struct UniswapV3PriceableSubgraphClient {
    dex: String,
    supports_get_all_pools_with_tvl: bool,
    pool_id_algorithm: Option<AmmPoolIdAlgorithm>,
    fee_unit: Option<u32>,
    client: SubgraphClient,
}

impl UniswapV3PriceableSubgraphClient {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        dex: String,
        url: String,
        supports_get_all_pools_with_tvl: bool,
        pool_id_algorithm: Option<AmmPoolIdAlgorithm>,
        fee_unit: Option<u32>,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            dex,
            supports_get_all_pools_with_tvl,
            pool_id_algorithm,
            fee_unit,
            client: SubgraphClient::new(url)?,
        })
    }
}

mod priceable;
mod processable;
mod ticks;
