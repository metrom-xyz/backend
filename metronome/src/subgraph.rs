pub mod amms;
mod blocks;
mod metrom;

use std::{sync::Arc, time::Duration};

use alloy::primitives::U256;
use amms::{
    concentrated_liquidity::ConcentratedLiquidityAmmSubgraphClient,
    full_range_liquidity::FullRangeLiquidityAmmSubgraphClient,
};
use chrono::NaiveDateTime;
use metrom_commons::{
    clients::subgraph::{SubgraphClientError, SubgraphQueryError},
    types::amm::{Amm, AmmLiquidity},
    utils::NaiveDateTimeFromU256Error,
};
use thiserror::Error;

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

#[derive(Default)]
pub struct AmmSubgraphClients {
    concentrated_liquidity: Vec<Arc<ConcentratedLiquidityAmmSubgraphClient>>,
    full_range: Vec<Arc<FullRangeLiquidityAmmSubgraphClient>>,
}

impl AmmSubgraphClients {
    pub fn add(&mut self, dex: String, amm: Amm, url: String) -> Result<(), SubgraphClientError> {
        match amm.liquidity_type() {
            AmmLiquidity::Concentrated => self.concentrated_liquidity.push(Arc::new(
                ConcentratedLiquidityAmmSubgraphClient::new(dex, amm, url)?,
            )),
            AmmLiquidity::FullRange => {
                self.full_range
                    .push(Arc::new(FullRangeLiquidityAmmSubgraphClient::new(
                        dex, amm, url,
                    )?))
            }
        };
        Ok(())
    }

    pub fn try_get_concentrated_liquidity(
        &self,
        dex: String,
        amm: Amm,
    ) -> Result<Arc<ConcentratedLiquidityAmmSubgraphClient>, SubgraphClientsError> {
        self.concentrated_liquidity
            .iter()
            .find(|client| client.dex == dex && client.amm == amm)
            .cloned()
            .ok_or(SubgraphClientsError::ConcentratedLiquidityV3Dex(dex))
    }

    pub fn try_get_full_range_liquidity(
        &self,
        dex: String,
        amm: Amm,
    ) -> Result<Arc<FullRangeLiquidityAmmSubgraphClient>, SubgraphClientsError> {
        self.full_range
            .iter()
            .find(|client| client.dex == dex && client.amm == amm)
            .cloned()
            .ok_or(SubgraphClientsError::StableSwap2Dex(dex))
    }
}
