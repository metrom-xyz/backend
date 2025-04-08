use std::time::Duration;

use crate::clients::subgraph::{SubgraphClient, SubgraphClientError};

use super::AmmSubgraphClient;

pub struct CurveSubgraphClient {
    client: SubgraphClient,
    page_size: usize,
}

impl CurveSubgraphClient {
    pub fn new(
        url: String,
        timeout: Duration,
        max_rps: u32,
        page_size: usize,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            client: SubgraphClient::new(url, timeout, max_rps)?,
            page_size,
        })
    }
}

impl AmmSubgraphClient for CurveSubgraphClient {
    fn dex(&self) -> String {
        "Curve".into()
    }
}

pub mod base_tokens;
pub mod campaigns;
