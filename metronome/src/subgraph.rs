pub mod amms;
mod blocks;
mod metrom;
pub mod stablecoins;

use std::time::Duration;

use alloy::primitives::{Address, I256, U256};
use chrono::NaiveDateTime;
use metrom_commons::{clients::subgraph::SubgraphQueryError, utils::NaiveDateTimeFromU256Error};
use thiserror::Error;

#[cfg(test)]
pub use blocks::MockBlocksSubgraphClient;
pub use blocks::{BlocksSubgraphClient, FetchBlockAtError, FetchLatestBlockError};

#[cfg(test)]
pub use metrom::MockMetromSubgraphClient;
pub use metrom::{
    FetchMetromDeploymentBlockError, FetchNewCampaignsInRangeError, IndexedSubgraphCampaign,
    IndexedSubgraphCampaignDistributables, IndexedSubgraphReward, MetromSubgraphClient,
};

use crate::{db::campaigns::Position, types::PoolUpdate};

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
pub trait AmmSubgraph: Send + Sync + 'static {
    async fn fetch_pool_tick_at_block(
        &self,
        block_number: i64,
        pool_address: Address,
    ) -> Result<Option<I256>, FetchPoolTickAtBlockError>;

    async fn fetch_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_address: Address,
    ) -> Result<Vec<Position>, FetchInitialCampaignPositionsError>;

    async fn fetch_pool_updates_in_range(
        &self,
        pool_address: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> Result<Vec<PoolUpdate>, FetchPoolUpdatesInRangeError>;
}

#[async_trait::async_trait]
pub trait StablecoinSubgraph: Send + Sync + 'static {}
