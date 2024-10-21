pub mod concentrated_liquidity_v3;
pub mod stable_swap_2;
pub mod stable_swap_3;

use std::collections::HashMap;

use alloy::primitives::{ruint::FromUintError, Address};
use concentrated_liquidity_v3::ConcentratedLiquidityV3AmmSubgraphClient;
use metrom_commons::{
    clients::subgraph::{SubgraphClientError, SubgraphQueryError},
    subgraphs::SerdeU256,
    types::amm::Amm,
};
use metrom_resolver_commons::Pool;
use stable_swap_2::StableSwap2AmmSubgraphClient;
use stable_swap_3::StableSwap3AmmSubgraphClient;
use thiserror::Error;

#[derive(Debug)]
pub struct PartiallyResolvedPool {
    pub dex: String,
    pub amm: Amm,
    pub token_addresses: Vec<Address>,
    pub fee: Option<f64>,
}

#[derive(Debug)]
pub struct FullPricedToken {
    pub address: Address,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub tvl: f64,
}

#[derive(Debug)]
pub struct FullPricedPool {
    pub dex: String,
    pub amm: Amm,
    pub address: Address,
    pub tokens: Vec<FullPricedToken>,
    pub fee: Option<f64>,
}

#[derive(Debug)]
pub struct PricedToken {
    pub address: Address,
    pub tvl: f64,
}

#[derive(Debug)]
pub struct PricedPool {
    pub address: Address,
    pub tokens: Vec<PricedToken>,
}

#[derive(Error, Debug)]
pub enum AmmSubgraphClientError {
    #[error("Could not instantiate subgraph client")]
    New(#[source] SubgraphClientError),
    #[error("Could not fetch data from the subgraph")]
    Fetch(#[source] SubgraphQueryError),
    #[error("Could not convert decimals to i32")]
    ConvertDecimals(#[source] FromUintError<i32>),
    #[error("Could not convert fee to u32")]
    ConvertFee(#[source] FromUintError<u32>),
}

#[async_trait::async_trait]
pub trait AmmSubgraphClient: Sync + Send {
    fn dex(&self) -> String;

    fn amm(&self) -> Amm;

    async fn fetch_all_pools(&self) -> Result<HashMap<Address, Pool>, AmmSubgraphClientError>;

    async fn fetch_partially_resolved_pools_by_addresses(
        &self,
        addresses: Vec<Address>,
    ) -> Result<HashMap<Address, PartiallyResolvedPool>, AmmSubgraphClientError>;

    async fn fetch_priced_pools_by_tokens(
        &self,
        base_token_addresses: Vec<Address>,
        quote_token_addresses: Vec<Address>,
    ) -> Result<Vec<PricedPool>, AmmSubgraphClientError>;

    async fn fetch_priced_pools_by_addresses(
        &self,
        addresses: Vec<Address>,
    ) -> Result<Vec<PricedPool>, SubgraphQueryError>;

    async fn fetch_full_priced_pools_containing_tokens(
        &self,
        addresses: Vec<Address>,
    ) -> Result<Vec<FullPricedPool>, AmmSubgraphClientError>;
}

pub fn get_subgraph_client(
    dex: String,
    amm: Amm,
    fee_unit: Option<f64>,
    endpoint: String,
) -> Result<Box<dyn AmmSubgraphClient>, AmmSubgraphClientError> {
    Ok(match amm {
        Amm::ConcentratedLiquidityV3 => Box::new(ConcentratedLiquidityV3AmmSubgraphClient::new(
            dex, fee_unit, endpoint,
        )?),
        Amm::StableSwap2 => Box::new(StableSwap2AmmSubgraphClient::new(dex, fee_unit, endpoint)?),
        Amm::StableSwap3 => Box::new(StableSwap3AmmSubgraphClient::new(dex, fee_unit, endpoint)?),
    })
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
