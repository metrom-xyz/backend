use std::collections::HashMap;

use alloy::primitives::{ruint::FromUintError, Address};
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{pools_amm_subgraph_schema as schema, SerdeAddress, SerdeU256},
    types::amm::Amm,
};
use thiserror::Error;

use crate::subgraph::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

use super::PartiallyResolvedAmmPool;

#[derive(Error, Debug)]
pub enum PoolsAmmSubgraphClientError {
    #[error("Could not fetch data from the subgraph")]
    Fetch(#[source] SubgraphQueryError),
    #[error("Could not convert fee to u32")]
    ConvertFee(#[source] FromUintError<u32>),
}

// pools by addresses query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "pools-amm-subgraph", graphql_type = "Token")]
pub struct WrappedTokenAddress {
    pub id: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "pools-amm-subgraph", graphql_type = "PoolToken")]
pub struct WrappedAmmPoolTokenData {
    pub data: WrappedTokenAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "pools-amm-subgraph", graphql_type = "Pool")]
struct SubgraphAmmPool {
    id: SerdeAddress,
    tokens: Vec<WrappedAmmPoolTokenData>,
    fee: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct AmmPoolsByAddressQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
    addresses: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "pools-amm-subgraph",
    graphql_type = "Query",
    variables = "AmmPoolsByAddressQueryVariables"
)]
struct AmmPoolsByAddressQuery {
    #[arguments(where: { id_in: $addresses })]
    pools: Vec<SubgraphAmmPool>,
}

pub struct PoolsAmmSubgraphClient {
    pub dex: String,
    pub amm: Amm,
    fee_unit: Option<f64>,
    client: SubgraphClient,
}

impl PoolsAmmSubgraphClient {
    pub fn new(
        dex: String,
        amm: Amm,
        fee_unit: Option<f64>,
        endpoint: String,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            dex,
            amm,
            fee_unit,
            client: SubgraphClient::new(endpoint, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)?,
        })
    }

    pub async fn fetch_partially_resolved_pools_by_addresses(
        &self,
        addresses: Vec<Address>,
    ) -> Result<HashMap<Address, PartiallyResolvedAmmPool>, PoolsAmmSubgraphClientError> {
        let mut pools = HashMap::new();
        let mut last_id = Address::ZERO;

        let addresses: Vec<SerdeAddress> = addresses.into_iter().map(SerdeAddress).collect();
        loop {
            let subgraph_pools = self
                .client
                .query(AmmPoolsByAddressQuery::build(
                    AmmPoolsByAddressQueryVariables {
                        page_size: Some(SUBGRAPH_PAGE_SIZE),
                        last_id: Some(SerdeAddress(last_id)),
                        addresses: Some(addresses.clone()),
                    },
                ))
                .await
                .map_err(PoolsAmmSubgraphClientError::Fetch)?
                .pools;

            last_id = if subgraph_pools.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                subgraph_pools.last().unwrap().id.0
            };

            for pool in subgraph_pools.into_iter() {
                let mut token_addresses: Vec<Address> = pool
                    .tokens
                    .into_iter()
                    .map(|token| token.data.id.0)
                    .collect();
                token_addresses.sort();

                pools.insert(
                    pool.id.0,
                    PartiallyResolvedAmmPool {
                        dex: self.dex.clone(),
                        amm: self.amm,
                        token_addresses,
                        fee: convert_subgraph_fee(pool.fee, self.fee_unit)
                            .map_err(PoolsAmmSubgraphClientError::ConvertFee)?,
                    },
                );
            }

            if last_id.is_zero() {
                break;
            }
        }

        Ok(pools)
    }
}

fn convert_subgraph_fee(
    fee: SerdeU256,
    fee_unit: Option<f64>,
) -> Result<Option<f64>, FromUintError<u32>> {
    Ok(if let Some(fee_unit) = fee_unit {
        let fee: u32 = fee.0.try_into()?;
        Some(fee as f64 / fee_unit * 100.0)
    } else {
        None
    })
}
