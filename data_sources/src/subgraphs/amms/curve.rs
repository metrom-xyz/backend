use chrono::NaiveDateTime;

use crate::{
    clients::gql::{GqlClient, GqlClientError},
    subgraphs::utils::check_subgraph_ready,
    traits::DataSource,
};

pub struct CurveSubgraphClient {
    client: GqlClient,
}

impl CurveSubgraphClient {
    pub fn new(url: String) -> Result<Self, GqlClientError> {
        Ok(Self {
            client: GqlClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for CurveSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

pub struct CurveBaseTokenSubgraphClient {
    dex: String,
    client: GqlClient,
}

impl CurveBaseTokenSubgraphClient {
    #[allow(clippy::too_many_arguments)]
    pub fn new(dex: String, url: String) -> Result<Self, GqlClientError> {
        Ok(Self {
            dex,
            client: GqlClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for CurveBaseTokenSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

pub mod base_tokens;
pub mod processable;
