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
    AmmSubgraphClient, FetchOwnsPoolError, FetchPoolTickAtBlockError,
    StreamInitialCampaignPositionsAtBlockError, StreamPoolUpdatesInBlocksRangeError,
};

pub use blocks_client::{BlocksSubgraphClient, FetchBlockAtError, FetchLatestBlockError};

pub use metrom_client::{
    FetchFactoryDeploymentBlockError, MetromSubgraphClient, StreamNewCampaingsInBlocksRangeError,
};
