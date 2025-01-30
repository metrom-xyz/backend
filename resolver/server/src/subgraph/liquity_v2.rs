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
    last_id: Option<SerdeAddress>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "CollateralsQueryVariables"
)]
struct CollateralsQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id })]
    collaterals: Vec<SubgraphCollateral>,
}

#[derive(QueryVariables, Debug)]
struct CollateralsByAddressQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
    id_in: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "CollateralsByAddressQueryVariables"
)]
struct CollateralsByAddressQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id, id_in: $id_in })]
    collaterals: Vec<SubgraphCollateral>,
}

// stability pools query struct

#[derive(Debug)]
pub struct PartiallyResolvedLiquityV2StabilityPool {
    pub collateral: Address,
    pub deposited_raw: U256,
    pub deposited: f64,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Collateral")]
struct SubgraphCollateralAddress {
    id: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "StabilityPool")]
struct SubgraphStabilityPoolDeposit {
    collateral: SubgraphCollateralAddress,
    deposited: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct StabilityPoolDepositsQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "StabilityPoolDepositsQueryVariables"
)]
struct StabilityPoolDepositsQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id })]
    stability_pools: Vec<SubgraphStabilityPoolDeposit>,
}

#[derive(QueryVariables, Debug)]
struct StabilityPoolDepositsByAddressQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
    collateral_in: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "StabilityPoolDepositsByAddressQueryVariables"
)]
struct StabilityPoolDepositsByAddressQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id, collateral_in: $collateral_in })]
    stability_pools: Vec<SubgraphStabilityPoolDeposit>,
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

    pub async fn fetch_collaterals(
        &self,
        addresses: HashSet<Address>,
    ) -> Result<
        (
            String,
            HashMap<Address, PartiallyResolvedLiquityV2Collateral>,
        ),
        LiquityV2SubgraphClientError,
    > {
        let mut collaterals = HashMap::new();
        let mut last_id = Address::ZERO;

        let id_in: Vec<SerdeAddress> = addresses.into_iter().map(SerdeAddress).collect();

        loop {
            let subgraph_collaterals = if id_in.is_empty() {
                self.client
                    .query(CollateralsQuery::build(CollateralsQueryVariables {
                        page_size: Some(SUBGRAPH_PAGE_SIZE),
                        last_id: Some(last_id.into()),
                    }))
                    .await
                    .map_err(LiquityV2SubgraphClientError::Fetch)?
                    .collaterals
            } else {
                self.client
                    .query(CollateralsByAddressQuery::build(
                        CollateralsByAddressQueryVariables {
                            page_size: Some(SUBGRAPH_PAGE_SIZE),
                            last_id: Some(last_id.into()),
                            id_in: Some(id_in.clone()),
                        },
                    ))
                    .await
                    .map_err(LiquityV2SubgraphClientError::Fetch)?
                    .collaterals
            };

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

    pub async fn fetch_stability_pool_deposits(
        &self,
        collaterals: HashSet<Address>,
    ) -> Result<
        (
            String,
            HashMap<Address, PartiallyResolvedLiquityV2StabilityPool>,
        ),
        LiquityV2SubgraphClientError,
    > {
        let mut stability_pool_deposits = HashMap::new();
        let mut last_id = Address::ZERO;

        let collateral_in: Vec<SerdeAddress> = collaterals.into_iter().map(SerdeAddress).collect();

        loop {
            let subgraph_stability_pool_deposits = if collateral_in.is_empty() {
                self.client
                    .query(StabilityPoolDepositsQuery::build(
                        StabilityPoolDepositsQueryVariables {
                            page_size: Some(SUBGRAPH_PAGE_SIZE),
                            last_id: Some(last_id.into()),
                        },
                    ))
                    .await
                    .map_err(LiquityV2SubgraphClientError::Fetch)?
                    .stability_pools
            } else {
                self.client
                    .query(StabilityPoolDepositsByAddressQuery::build(
                        StabilityPoolDepositsByAddressQueryVariables {
                            page_size: Some(SUBGRAPH_PAGE_SIZE),
                            last_id: Some(last_id.into()),
                            collateral_in: Some(collateral_in.clone()),
                        },
                    ))
                    .await
                    .map_err(LiquityV2SubgraphClientError::Fetch)?
                    .stability_pools
            };

            last_id = if subgraph_stability_pool_deposits.len() < SUBGRAPH_PAGE_SIZE as usize {
                Address::ZERO
            } else {
                subgraph_stability_pool_deposits.last().unwrap().id.0
            };

            for subgraph_stability_pool_deposit in subgraph_stability_pool_deposits.into_iter() {
                let decimals = subgraph_stability_pool_deposit
                    .decimals
                    .0
                    .try_into()
                    .map_err(LiquityV2SubgraphClientError::ConvertDecimals)?;

                let parsed_debt: f64 = format_units(subgraph_stability_pool_deposit.debt.0, 18)
                    .map_err(LiquityV2SubgraphClientError::HumanizeAmount)?
                    .parse()
                    .map_err(LiquityV2SubgraphClientError::ParseHumanizedAmount)?;

                stability_pool_deposits.insert(
                    subgraph_stability_pool_deposit.id.0,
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

        Ok((self.brand.clone(), stability_pool_deposits))
    }
}
