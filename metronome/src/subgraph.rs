mod amms;
mod blocks;
mod metrom;

use std::{sync::Arc, time::Duration};

use alloy::primitives::{Address, I256, U256};
use amms::{
    concentrated_liquidity_v3::ConcentratedLiquidityV3AmmSubgraphClient,
    stable_swap_2::StableSwap2AmmSubgraphClient, stable_swap_3::StableSwap3AmmSubgraphClient,
};
use chrono::NaiveDateTime;
use metrom_commons::{
    clients::subgraph::{SubgraphClientError, SubgraphQueryError},
    types::amm::Amm,
    utils::NaiveDateTimeFromU256Error,
};
use thiserror::Error;

use crate::{
    db::campaigns::Position,
    types::{ConcentratedPoolUpdatePayload, FullRangePoolUpdatePayload, PoolUpdate},
};

#[cfg(test)]
pub use blocks::MockBlocksSubgraphClient;
pub use blocks::{BlocksSubgraphClient, FetchBlockAtError, FetchLatestBlockError};

#[cfg(test)]
pub use metrom::MockMetromSubgraphClient;
pub use metrom::{
    FetchMetromDeploymentBlockError, FetchNewCampaignsInRangeError, IndexedSubgraphCampaign,
    MetromSubgraphClient,
};

const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
const SUBGRAPH_MAX_RPS: u32 = 3;
const SUBGRAPH_PAGE_SIZE: i32 = 500;

#[derive(Error, Debug)]
pub enum FetchPoolTickAtBlockError {
    #[error("Could not convert block number {0} to i32")]
    ConvertBlockNumber(U256),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("No pool with id {0} found")]
    NoPool(String),
}

#[derive(Error, Debug)]
pub enum FetchInitialCampaignPositionsError {
    #[error("Could not convert block number {0} to i32")]
    ConvertBlockNumber(U256),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
}

#[derive(Error, Debug)]
pub enum FetchPoolUpdatesInRangeError {
    #[error("Invalid time range given: {0} comes before or is the same as {1}")]
    InvalidRange(NaiveDateTime, NaiveDateTime),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("Error while converting update timestamp to date")]
    ConvertTimestamp(#[source] NaiveDateTimeFromU256Error),
    #[error("Uknown pool update encountered")]
    UnknownUpdate,
}

#[async_trait::async_trait]
pub trait AmmSubgraphClient: Sync + Send {
    type PoolUpdatePayload;

    fn for_dex(&self, dex: &str) -> bool;

    async fn fetch_initial_campaign_positions<'a>(
        &self,
        block_number: i64,
        pool_address: Address,
        whitelist: Option<&'a Vec<Address>>,
        blacklist: Option<&'a Vec<Address>>,
    ) -> Result<Vec<Position>, FetchInitialCampaignPositionsError>;

    async fn fetch_pool_updates_in_range(
        &self,
        pool_address: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
        whitelist: Option<Vec<Address>>,
        blacklist: Option<Vec<Address>>,
    ) -> Result<Vec<PoolUpdate<Self::PoolUpdatePayload>>, FetchPoolUpdatesInRangeError>;
}

#[async_trait::async_trait]
pub trait ConcentratedLiquidityAmmSubgraphClient:
    AmmSubgraphClient<PoolUpdatePayload = ConcentratedPoolUpdatePayload>
{
    async fn fetch_pool_tick_at_block(
        &self,
        block_number: i64,
        pool_address: Address,
    ) -> Result<I256, FetchPoolTickAtBlockError>;
}

#[async_trait::async_trait]
pub trait FullRangeLiquidityAmmSubgraphClient:
    AmmSubgraphClient<PoolUpdatePayload = FullRangePoolUpdatePayload>
{
}

#[derive(Error, Debug)]
pub enum SubgraphClientsError {
    #[error("The AMM {0} given for the client is invalid")]
    InvalidAmm(Amm),
    #[error("Could not find a concentrated liquidity v3 client for dex {0}")]
    ConcentratedLiquidityV3Dex(String),
    #[error("Could not find a stable swap 2 liquidity client for dex {0}")]
    StableSwap2Dex(String),
    #[error("Could not find a stable swap 3 liquidity client for dex {0}")]
    StableSwap3Dex(String),
}

pub struct AmmSubgraphClients {
    concentrated_liquidity_v3: Vec<Arc<ConcentratedLiquidityV3AmmSubgraphClient>>,
    stable_swap_2: Vec<Arc<StableSwap2AmmSubgraphClient>>,
    stable_swap_3: Vec<Arc<StableSwap3AmmSubgraphClient>>,
}

impl AmmSubgraphClients {
    pub fn new() -> Self {
        Self {
            concentrated_liquidity_v3: vec![],
            stable_swap_2: vec![],
            stable_swap_3: vec![],
        }
    }

    pub fn add(&mut self, dex: String, amm: Amm, url: String) -> Result<(), SubgraphClientError> {
        match amm {
            Amm::ConcentratedLiquidityV3 => self.concentrated_liquidity_v3.push(Arc::new(
                ConcentratedLiquidityV3AmmSubgraphClient::new(dex, url)?,
            )),
            Amm::StableSwap2 => self
                .stable_swap_2
                .push(Arc::new(StableSwap2AmmSubgraphClient::new(dex, url)?)),
            Amm::StableSwap3 => self
                .stable_swap_3
                .push(Arc::new(StableSwap3AmmSubgraphClient::new(dex, url)?)),
        };
        Ok(())
    }

    pub fn try_get_concentrated_liquidity_v3(
        &self,
        dex: String,
    ) -> Result<Arc<ConcentratedLiquidityV3AmmSubgraphClient>, SubgraphClientsError> {
        self.concentrated_liquidity_v3
            .iter()
            .find(|client| client.for_dex(&dex))
            .map(|client| client.clone())
            .ok_or(SubgraphClientsError::ConcentratedLiquidityV3Dex(dex))
    }

    pub fn try_get_stable_swap_2(
        &self,
        dex: String,
    ) -> Result<Arc<StableSwap2AmmSubgraphClient>, SubgraphClientsError> {
        self.stable_swap_2
            .iter()
            .find(|client| client.for_dex(&dex))
            .map(|client| client.clone())
            .ok_or(SubgraphClientsError::StableSwap2Dex(dex))
    }

    pub fn try_get_stable_swap_3(
        &self,
        dex: String,
    ) -> Result<Arc<StableSwap3AmmSubgraphClient>, SubgraphClientsError> {
        self.stable_swap_3
            .iter()
            .find(|client| client.for_dex(&dex))
            .map(|client| client.clone())
            .ok_or(SubgraphClientsError::StableSwap3Dex(dex))
    }
}
