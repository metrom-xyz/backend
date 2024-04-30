mod amm;
mod blocks;
mod metrom;
mod queries;

use thiserror::Error;

#[derive(Error, Debug)]
pub enum SubgraphClientError {
    #[error("Could not parse URL")]
    Url(#[source] reqwest::Error),
    #[error("Could not build inner reqwest client from URL")]
    InnerClient(#[source] reqwest::Error),
}

pub use amm::{
    AmmSubgraphClient, AmmSubgraphOps, AsyncAmmSubgraphOps,
    FetchInitialCampaignPositionsAtBlockError, FetchOwnsPoolError, FetchPoolTickAtBlockError,
    FetchPoolUpdatesInBlocksRangeError, SyncAmmSubgraphOps,
};

#[cfg(test)]
pub use amm::MockAmmSubgraphClient;

pub use blocks::{
    AsyncBlocksSubgraphOps, BlocksSubgraphClient, BlocksSubgraphOps, FetchBlockAtError,
    FetchLatestBlockError,
};

#[cfg(test)]
pub use blocks::MockBlocksSubgraphClient;

pub use metrom::{
    FetchFactoryDeploymentBlockError, FetchNewCampaingsInBlocksRangeError, MetromSubgraphClient,
    MetromSubgraphOps,
};

#[cfg(test)]
pub use metrom::MockMetromSubgraphClient;
