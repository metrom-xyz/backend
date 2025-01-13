use metrom_commons::clients::subgraph::{SubgraphClient, SubgraphClientError};

use crate::subgraph::StablecoinSubgraph;

use super::super::{SUBGRAPH_MAX_RPS, SUBGRAPH_TIMEOUT};

pub struct LiquityV2StablecoinSubgraphClient {
    _client: SubgraphClient,
}

impl LiquityV2StablecoinSubgraphClient {
    pub fn new<U: reqwest::IntoUrl + 'static>(url: U) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            _client: SubgraphClient::new(url, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)?,
        })
    }
}

#[async_trait::async_trait]
impl StablecoinSubgraph for LiquityV2StablecoinSubgraphClient {}
