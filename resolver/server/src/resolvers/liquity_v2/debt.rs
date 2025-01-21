use std::{collections::HashMap, sync::Arc};

use alloy::primitives::Address;
use futures::{stream::FuturesUnordered, StreamExt};
use metrom_commons::clients::GetRetryableRpcHttpClientError;

use crate::subgraph::liquity_v2::{LiquityV2SubgraphClient, LiquityV2SubgraphClientError};

pub struct LiquityV2DebtResolver {
    chain_id: i32,
    liquity_v2_subgraph_clients: Arc<Vec<LiquityV2SubgraphClient>>,
}

impl LiquityV2DebtResolver {
    pub fn new(
        chain_id: i32,
        liquity_v2_subgraph_clients: Arc<Vec<LiquityV2SubgraphClient>>,
    ) -> Result<Self, GetRetryableRpcHttpClientError> {
        Ok(Self {
            chain_id,
            liquity_v2_subgraph_clients,
        })
    }

    pub async fn resolve(
        &self,
        brands_and_collaterals: HashMap<String, Vec<Address>>,
    ) -> Result<(i32, HashMap<String, f64>), LiquityV2SubgraphClientError> {
        let mut resolved = HashMap::new();

        if brands_and_collaterals.is_empty() {
            return Ok((self.chain_id, resolved));
        }

        let mut futures: FuturesUnordered<_> = FuturesUnordered::new();

        for (brand, collaterals) in brands_and_collaterals.into_iter() {
            if let Some(subgraph_client) = self
                .liquity_v2_subgraph_clients
                .iter()
                .find(|client| &client.brand == &brand)
            {
                futures.push(subgraph_client.fetch_debt(collaterals.into_iter().collect()));
            }
        }

        while let Some(result) = futures.next().await {
            let (brand, debt) = result?;
            resolved.insert(brand.clone(), debt);
        }

        Ok((self.chain_id, resolved))
    }
}
