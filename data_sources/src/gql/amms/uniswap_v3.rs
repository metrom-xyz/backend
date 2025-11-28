use chrono::NaiveDateTime;
use metrom_commons::types::amm_pool_id_algorithm::AmmPoolIdAlgorithm;

use crate::{
    clients::gql::{GqlClient, GqlClientError},
    gql::utils::check_subgraph_ready,
    traits::{DataSource, tokenized_vault::TokenizedVaultDataSource},
};

pub struct UniswapV3SubgraphClient {
    client: GqlClient,
    tokenized_vaults: Vec<Box<dyn TokenizedVaultDataSource>>,
}

impl UniswapV3SubgraphClient {
    pub fn new(
        url: String,
        tokenized_vaults: Vec<Box<dyn TokenizedVaultDataSource>>,
    ) -> Result<Self, GqlClientError> {
        Ok(Self {
            client: GqlClient::new(url)?,
            tokenized_vaults,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for UniswapV3SubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

pub struct UniswapV3PriceableSubgraphClient {
    dex: String,
    supports_get_all_pools_with_tvl: bool,
    pool_id_algorithm: Option<AmmPoolIdAlgorithm>,
    fee_unit: Option<u32>,
    client: GqlClient,
}

impl UniswapV3PriceableSubgraphClient {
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
impl DataSource for UniswapV3PriceableSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

mod priceable;
mod processable;
mod ticks;
