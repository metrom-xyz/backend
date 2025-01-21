use std::{collections::HashSet, num::ParseFloatError};

use alloy::primitives::{
    utils::{format_units, UnitsError},
    Address, U256,
};
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{liquity_v2_subgraph_schema as schema, SerdeAddress, SerdeU256},
};
use thiserror::Error;

use super::{SUBGRAPH_MAX_RPS, SUBGRAPH_TIMEOUT};

// common query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Collateral")]
struct SubgraphCollateralDebt {
    debt: SerdeU256,
}

// total debt query structs

#[derive(QueryVariables, Debug)]
struct TotalDebtQueryVariables {
    debt_gt: Option<SerdeU256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "TotalDebtQueryVariables"
)]
struct TotalDebtQuery {
    #[arguments(first: 1000, where: { debt_gt: $debt_gt })]
    collaterals: Vec<SubgraphCollateralDebt>,
}

// debt by collateral query structs

#[derive(QueryVariables, Debug)]
struct CollateralDebtQueryVariables {
    debt_gt: Option<SerdeU256>,
    id_in: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "CollateralDebtQueryVariables"
)]
struct CollateralDebtQuery {
    #[arguments(first: 1000, where: { id_in: $id_in, debt_gt: $debt_gt })]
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

    pub async fn fetch_debt(
        &self,
        collaterals: HashSet<Address>,
    ) -> Result<(String, f64), LiquityV2SubgraphClientError> {
        let collaterals = if collaterals.is_empty() {
            self.client
                .query(TotalDebtQuery::build(TotalDebtQueryVariables {
                    debt_gt: Some(U256::ZERO.into()),
                }))
                .await
                .map_err(LiquityV2SubgraphClientError::Fetch)?
                .collaterals
        } else {
            let id_in: Vec<SerdeAddress> = collaterals
                .into_iter()
                .map(|collateral| collateral.into())
                .collect();

            self.client
                .query(CollateralDebtQuery::build(CollateralDebtQueryVariables {
                    debt_gt: Some(U256::ZERO.into()),
                    id_in: Some(id_in.clone()),
                }))
                .await
                .map_err(LiquityV2SubgraphClientError::Fetch)?
                .collaterals
        };

        let mut debt = 0.0;
        for collateral in collaterals.into_iter() {
            let parsed_debt: f64 = format_units(collateral.debt.0, 18)
                .map_err(LiquityV2SubgraphClientError::HumanizeAmount)?
                .parse()
                .map_err(LiquityV2SubgraphClientError::ParseHumanizedAmount)?;
            debt += parsed_debt;
        }

        Ok((self.brand.clone(), debt))
    }
}
