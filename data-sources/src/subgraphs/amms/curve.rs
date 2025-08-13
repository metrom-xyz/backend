use crate::subgraphs::client::{SubgraphClient, SubgraphClientError};

pub struct CurveSubgraphClient {
    client: SubgraphClient,
}

impl CurveSubgraphClient {
    pub fn new(url: String) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            client: SubgraphClient::new(url)?,
        })
    }
}

pub struct CurveBaseTokenSubgraphClient {
    dex: String,
    client: SubgraphClient,
}

impl CurveBaseTokenSubgraphClient {
    #[allow(clippy::too_many_arguments)]
    pub fn new(dex: String, url: String) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            dex,
            client: SubgraphClient::new(url)?,
        })
    }
}

pub mod base_tokens;
pub mod processable;
