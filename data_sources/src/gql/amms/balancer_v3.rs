use chrono::NaiveDateTime;

use crate::{
    clients::gql::{GqlClient, GqlClientError},
    gql::utils::check_subgraph_ready,
    traits::{DataSource, tokenized_vault::TokenizedVaultDataSource},
};

pub struct BalancerV3SubgraphClient {
    client: GqlClient,
    tokenized_vaults: Vec<Box<dyn TokenizedVaultDataSource>>,
}

impl BalancerV3SubgraphClient {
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
impl DataSource for BalancerV3SubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

pub struct BalancerV3GaugesSubgraphClient {
    client: GqlClient,
}

impl BalancerV3GaugesSubgraphClient {
    pub fn new(url: String) -> Result<Self, GqlClientError> {
        Ok(Self {
            client: GqlClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for BalancerV3GaugesSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

pub struct BalancerV3BaseTokenSubgraphClient {
    dex: String,
    client: GqlClient,
}

impl BalancerV3BaseTokenSubgraphClient {
    pub fn new(dex: String, url: String) -> Result<Self, GqlClientError> {
        Ok(Self {
            dex,
            client: GqlClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for BalancerV3BaseTokenSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

mod base_token;
mod gauges;
mod processable;
