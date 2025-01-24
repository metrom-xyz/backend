use std::{
    collections::{HashMap, HashSet},
    num::ParseFloatError,
};

use alloy::primitives::{
    ruint::FromUintError,
    utils::{format_units, UnitsError},
    Address, U256,
};
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{liquity_v2_subgraph_schema as schema, SerdeAddress, SerdeU256},
};
use thiserror::Error;

use super::{convert_tvl, ConvertTvlError, SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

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

// collaterals query struct

#[derive(Debug)]
pub struct PartiallyResolvedLiquityV2Collateral {
    pub name: String,
    pub symbol: String,
    pub decimals: i32,
    pub deposited_raw: U256,
    pub deposited: f64,
    pub debt: f64,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Collateral")]
struct SubgraphCollateral {
    id: SerdeAddress,
    name: String,
    symbol: String,
    decimals: SerdeU256,
    deposited: SerdeU256,
    debt: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct CollateralsQueryVariables {
    page_size: Option<i32>,
    debt_gt: Option<SerdeU256>,
    last_id: Option<SerdeAddress>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "CollateralsQueryVariables"
)]
struct CollateralsQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id, debt_gt: $debt_gt })]
    collaterals: Vec<SubgraphCollateral>,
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
    #[error("Could not convert decimals to i32")]
    ConvertDecimals(#[source] FromUintError<i32>),
    #[error("Could not convert TVL")]
    Tvl(#[source] ConvertTvlError),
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

    pub async fn fetch_collaterals(
        &self,
    ) -> Result<
        (
            String,
            HashMap<Address, PartiallyResolvedLiquityV2Collateral>,
        ),
        LiquityV2SubgraphClientError,
    > {
        let mut collaterals = HashMap::new();
        let mut last_id = Address::ZERO;

        loop {
            let subgraph_collaterals = self
                .client
                .query(CollateralsQuery::build(CollateralsQueryVariables {
                    page_size: Some(SUBGRAPH_PAGE_SIZE),
                    debt_gt: Some(U256::ZERO.into()),
                    last_id: Some(last_id.into()),
                }))
                .await
                .map_err(LiquityV2SubgraphClientError::Fetch)?
                .collaterals;

            last_id = if subgraph_collaterals.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                subgraph_collaterals.last().unwrap().id.0
            };

            for subgraph_collateral in subgraph_collaterals.into_iter() {
                let decimals = subgraph_collateral
                    .decimals
                    .0
                    .try_into()
                    .map_err(LiquityV2SubgraphClientError::ConvertDecimals)?;

                let parsed_debt: f64 = format_units(subgraph_collateral.debt.0, 18)
                    .map_err(LiquityV2SubgraphClientError::HumanizeAmount)?
                    .parse()
                    .map_err(LiquityV2SubgraphClientError::ParseHumanizedAmount)?;

                collaterals.insert(
                    subgraph_collateral.id.0,
                    PartiallyResolvedLiquityV2Collateral {
                        symbol: subgraph_collateral.symbol,
                        name: subgraph_collateral.name,
                        decimals,
                        debt: parsed_debt,
                        deposited_raw: subgraph_collateral.deposited.0,
                        deposited: convert_tvl(decimals, subgraph_collateral.deposited.0)
                            .map_err(LiquityV2SubgraphClientError::Tvl)?,
                    },
                );
            }

            if last_id == Address::ZERO {
                break;
            }
        }

        Ok((self.brand.clone(), collaterals))
    }
}
