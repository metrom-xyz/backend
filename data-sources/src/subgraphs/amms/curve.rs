use crate::clients::gql::{GqlClient, GqlClientError};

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

pub mod base_tokens;
pub mod processable;
