use chrono::NaiveDateTime;

use crate::{
    clients::gql::{GqlClient, GqlClientError},
    gql::utils::check_subgraph_ready,
    traits::DataSource,
};

pub struct StabullSubgraphClient {
    client: GqlClient,
}

impl StabullSubgraphClient {
    pub fn new(url: String) -> Result<Self, GqlClientError> {
        Ok(Self {
            client: GqlClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for StabullSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}
pub struct StabullPriceableSubgraphClient {
    dex: String,
    supports_get_all_pools_with_tvl: bool,
    client: GqlClient,
}

impl StabullPriceableSubgraphClient {
    pub fn new(
        dex: String,
        url: String,
        supports_get_all_pools_with_tvl: bool,
    ) -> Result<Self, GqlClientError> {
        Ok(Self {
            dex,
            supports_get_all_pools_with_tvl,
            client: GqlClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for StabullPriceableSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

mod priceable;
mod processable;
