use std::collections::HashSet;

use alloy::primitives::Address;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{amm_subgraph_schema as schema, SerdeAddress},
};

use super::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

// all pools query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Pool")]
struct WrappedPoolAddress {
    id: SerdeAddress,
}

#[derive(QueryVariables, Debug)]
struct AllPoolAddressesQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "amm-subgraph",
    graphql_type = "Query",
    variables = "AllPoolAddressesQueryVariables"
)]
struct AllPoolAddressesQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id })]
    pools: Vec<WrappedPoolAddress>,
}

pub struct AmmSubgraphClient {
    pub chain_id: i32,
    client: SubgraphClient,
}

impl AmmSubgraphClient {
    pub fn new(chain_id: i32, endpoint: String) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            chain_id,
            client: SubgraphClient::new(endpoint, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)?,
        })
    }

    pub async fn fetch_all_pool_addresses(&self) -> Result<HashSet<Address>, SubgraphQueryError> {
        let mut addresses = HashSet::new();
        let mut last_id = Address::ZERO;

        loop {
            let pools = self
                .client
                .query(AllPoolAddressesQuery::build(
                    AllPoolAddressesQueryVariables {
                        page_size: Some(SUBGRAPH_PAGE_SIZE),
                        last_id: Some(SerdeAddress(last_id)),
                    },
                ))
                .await?
                .pools;

            last_id = if pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                pools.last().unwrap().id.0
            };

            addresses.extend(pools.into_iter().map(|pool| pool.id.0));

            if last_id.is_zero() {
                break;
            }
        }

        Ok(addresses)
    }
}
