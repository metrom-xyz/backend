pub mod priceable;
pub mod processable;
pub mod ticks;

use chrono::NaiveDateTime;
use metrom_commons::types::amm_pool_id_algorithm::AmmPoolIdAlgorithm;

use crate::{
    clients::gql::{GqlClient, GqlClientError},
    gql::utils::check_subgraph_ready,
    traits::DataSource,
};

pub struct UniswapV3OfficialSubgraphClient {
    client: GqlClient,
}

impl UniswapV3OfficialSubgraphClient {
    pub fn new(url: String) -> Result<Self, GqlClientError> {
        Ok(Self {
            client: GqlClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for UniswapV3OfficialSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

pub struct UniswapV3OfficialPriceableSubgraphClient {
    dex: String,
    supports_get_all_pools_with_tvl: bool,
    pool_id_algorithm: Option<AmmPoolIdAlgorithm>,
    fee_unit: Option<u32>,
    client: GqlClient,
}

impl UniswapV3OfficialPriceableSubgraphClient {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        dex: String,
        url: String,
        supports_get_all_pools_with_tvl: bool,
        pool_id_algorithm: Option<AmmPoolIdAlgorithm>,
        fee_unit: Option<u32>,
    ) -> Result<Self, GqlClientError> {
        Ok(Self {
            dex,
            supports_get_all_pools_with_tvl,
            pool_id_algorithm,
            fee_unit,
            client: GqlClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for UniswapV3OfficialPriceableSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}
