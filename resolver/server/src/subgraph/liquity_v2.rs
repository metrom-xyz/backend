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

use super::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

// collaterals query struct

#[derive(Debug)]
pub struct PartiallyResolvedLiquityV2Collateral {
    pub name: String,
    pub symbol: String,
    pub decimals: i32,
    pub tvl: U256,
    pub minted_debt: f64,
    pub stability_pool_debt: f64,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "liquity-v2-subgraph", graphql_type = "Collateral")]
struct SubgraphCollateral {
    id: SerdeAddress,
    name: String,
    symbol: String,
    decimals: SerdeU256,
    tvl: SerdeU256,
    minted_debt: SerdeU256,
    stability_pool_debt: SerdeU256,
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

                let parsed_minted_debt: f64 = format_units(subgraph_collateral.minted_debt.0, 18)
                    .map_err(LiquityV2SubgraphClientError::HumanizeAmount)?
                    .parse()
                    .map_err(LiquityV2SubgraphClientError::ParseHumanizedAmount)?;

                let parsed_stability_pool_debt: f64 =
                    format_units(subgraph_collateral.stability_pool_debt.0, 18)
                        .map_err(LiquityV2SubgraphClientError::HumanizeAmount)?
                        .parse()
                        .map_err(LiquityV2SubgraphClientError::ParseHumanizedAmount)?;

                collaterals.insert(
                    subgraph_collateral.id.0,
                    PartiallyResolvedLiquityV2Collateral {
                        symbol: subgraph_collateral.symbol,
                        name: subgraph_collateral.name,
                        decimals,
                        tvl: subgraph_collateral.tvl.0,
                        minted_debt: parsed_minted_debt,
                        stability_pool_debt: parsed_stability_pool_debt,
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
