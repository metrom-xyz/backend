mod amm;
mod blocks;
mod metrom;

use std::time::Duration;

#[cfg(test)]
pub use amm::MockAmmSubgraphClient;
pub use amm::{
    AmmSubgraphClient, FetchInitialCampaignPositionsError, FetchPoolTickAtBlockError,
    FetchPoolUpdatesInRangeError,
};

#[cfg(test)]
pub use blocks::MockBlocksSubgraphClient;
pub use blocks::{BlocksSubgraphClient, FetchBlockAtError, FetchLatestBlockError};

#[cfg(test)]
pub use metrom::MockMetromSubgraphClient;
pub use metrom::{
    FetchMetromDeploymentBlockError, FetchNewCampaignsInRangeError, MetromSubgraphClient,
};

const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
const SUBGRAPH_MAX_RPS: u32 = 3;
const SUBGRAPH_PAGE_SIZE: i32 = 500;
