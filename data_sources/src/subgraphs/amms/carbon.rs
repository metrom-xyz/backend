use crate::clients::gql::{GqlClient, GqlClientError};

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

mod priceable;
mod processable;
mod ticks;
