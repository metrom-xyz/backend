use chrono::NaiveDateTime;

use crate::{
    clients::gql::{GqlClient, GqlClientError},
    gql::utils::check_subgraph_ready,
    traits::DataSource,
};

pub struct VelodromeSubgraphClient {
    client: GqlClient,
    supports_realtime: bool,
}

impl VelodromeSubgraphClient {
    pub fn new(url: String, supports_realtime: bool) -> Result<Self, GqlClientError> {
        Ok(Self {
            client: GqlClient::new(url)?,
            supports_realtime,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for VelodromeSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

pub struct VelodromePriceableSubgraphClient {
    dex: String,
    supports_get_all_pools_with_tvl: bool,
    fee_unit: Option<u32>,
    client: GqlClient,
}

impl VelodromePriceableSubgraphClient {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        dex: String,
        url: String,
        supports_get_all_pools_with_tvl: bool,
        fee_unit: Option<u32>,
    ) -> Result<Self, GqlClientError> {
        Ok(Self {
            dex,
            supports_get_all_pools_with_tvl,
            fee_unit,
            client: GqlClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for VelodromePriceableSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

mod priceable;
mod processable;
mod ticks;
