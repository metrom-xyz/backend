use chrono::NaiveDateTime;

use crate::{
    clients::gql::{GqlClient, GqlClientError},
    subgraphs::utils::check_subgraph_ready,
    traits::DataSource,
};

pub struct CarbonSubgraphClient {
    client: GqlClient,
}

impl CarbonSubgraphClient {
    pub fn new(url: String) -> Result<Self, GqlClientError> {
        Ok(Self {
            client: GqlClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for CarbonSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

pub struct CarbonPriceableSubgraphClient {
    dex: String,
    client: GqlClient,
    supports_get_all_pools_with_tvl: bool,
}

impl CarbonPriceableSubgraphClient {
    pub fn new(
        dex: String,
        url: String,
        supports_get_all_pools_with_tvl: bool,
    ) -> Result<Self, GqlClientError> {
        Ok(Self {
            dex,
            client: GqlClient::new(url)?,
            supports_get_all_pools_with_tvl,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for CarbonPriceableSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

mod priceable;
mod processable;
mod ticks;
