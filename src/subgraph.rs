mod amm_client;
mod blocks_client;
mod metrom_client;
mod queries;

use thiserror::Error;

#[derive(Error, Debug)]
pub enum SubgraphClientError {
    #[error("Could not parse URL")]
    Url(#[source] reqwest::Error),
    #[error("Could not build inner reqwest client from URL")]
    InnerClient(#[source] reqwest::Error),
}

pub use amm_client::{
    AmmSubgraphClient, AmmSubgraphOps, FetchInitialCampaignPositionsAtBlockError,
    FetchOwnsPoolError, FetchPoolTickAtBlockError, FetchPoolUpdatesInBlocksRangeError,
};

#[cfg(test)]
pub use amm_client::MockAmmSubgraphClient;

pub use blocks_client::{
    BlocksSubgraphClient, BlocksSubgraphOps, FetchBlockAtError, FetchLatestBlockError,
};

#[cfg(test)]
pub use blocks_client::MockBlocksSubgraphClient;

pub use metrom_client::{
    FetchFactoryDeploymentBlockError, FetchNewCampaingsInBlocksRangeError, MetromSubgraphClient,
    MetromSubgraphOps,
};

#[cfg(test)]
pub use metrom_client::MockMetromSubgraphClient;
