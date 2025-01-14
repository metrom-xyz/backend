use std::num::ParseFloatError;

use alloy::primitives::{
    utils::{format_units, UnitsError},
    Bytes, U256,
};
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{liquity_v2_subgraph_schema as schema, SerdeBytes, SerdeU256},
};
use thiserror::Error;

use super::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

// collateral debts query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Collateral")]
struct SubgraphCollateralDebt {
    id: SerdeBytes,
    debt: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct CollateralDebtsQueryVariables {
    page_size: Option<i32>,
    debt_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "CollateralDebtsQueryVariables"
)]
struct CollateralDebtsQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id, debt_gt: $debt_gt })]
    collaterals: Vec<SubgraphCollateralDebt>,
}

#[derive(Error, Debug)]
pub enum LiquityV2SubgraphClientError {
    #[error("Could not instantiate subgraph client")]
    New(#[source] SubgraphClientError),
    #[error("Could not fetch data from the subgraph")]
    Fetch(#[source] SubgraphQueryError),
    #[error("Could not humanize amount")]
    HumanizeAmount(#[source] UnitsError),
    #[error("Could not parse humanized amount to f64")]
    ParseHumanizedAmount(#[source] ParseFloatError),
}

pub struct LiquityV2SubgraphClient {
    pub brand: String,
    client: SubgraphClient,
}

impl LiquityV2SubgraphClient {
    pub fn new(brand: String, endpoint: String) -> Result<Self, LiquityV2SubgraphClientError> {
        Ok(Self {
            brand,
            client: SubgraphClient::new(endpoint, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)
                .map_err(LiquityV2SubgraphClientError::New)?,
        })
    }

    pub async fn fetch_total_debt(&self) -> Result<(String, f64), LiquityV2SubgraphClientError> {
        let mut debt = 0.0;
        let mut last_id = Bytes::new();

        loop {
            let collaterals = self
                .client
                .query(CollateralDebtsQuery::build(CollateralDebtsQueryVariables {
                    page_size: Some(SUBGRAPH_PAGE_SIZE),
                    debt_gt: Some(U256::ZERO.into()),
                    last_id: Some(last_id.into()),
                }))
                .await
                .map_err(LiquityV2SubgraphClientError::Fetch)?
                .collaterals;

            last_id = if collaterals.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                collaterals.last().unwrap().id.0.clone()
            };

            for collateral in collaterals.into_iter() {
                let parsed_debt: f64 = format_units(collateral.debt.0, 18)
                    .map_err(LiquityV2SubgraphClientError::HumanizeAmount)?
                    .parse()
                    .map_err(LiquityV2SubgraphClientError::ParseHumanizedAmount)?;
                debt += parsed_debt;
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok((self.brand.clone(), debt))
    }
}
