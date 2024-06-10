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
    AmmSubgraph, AmmSubgraphClient, FetchInitialCampaignPositionsAtBlockError, FetchOwnsPoolError,
    FetchPoolTickAtBlockError, FetchPoolUpdatesInRangeError,
};

#[cfg(test)]
pub use amm::MockAmmSubgraph;

pub use blocks::{BlocksSubgraph, BlocksSubgraphClient, FetchBlockAtError, FetchLatestBlockError};

#[cfg(test)]
pub use blocks::MockBlocksSubgraph;

pub use metrom::{
    FetchMetromDeploymentBlockError, FetchNewCampaingsInBlocksRangeError, MetromSubgraph,
    MetromSubgraphClient,
};

#[cfg(test)]
pub use metrom::MockMetromSubgraph;
