use chrono::NaiveDateTime;

use crate::{
    clients::gql::{GqlClient, GqlClientError},
    gql::utils::check_subgraph_ready,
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

pub struct CarbonBaseTokenSubgraphClient {
    dex: String,
    client: GqlClient,
}

impl CarbonBaseTokenSubgraphClient {
    pub fn new(dex: String, url: String) -> Result<Self, GqlClientError> {
        Ok(Self {
            dex,
            client: GqlClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for CarbonBaseTokenSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

mod base_token;
mod processable;
mod ticks;
