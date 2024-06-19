#[cynic::schema("amm-subgraph")]
mod amm_subgraph_schema {}

#[cynic::schema("blocks-subgraph")]
mod blocks_subgraph_schema {}

#[cynic::schema("metrom-subgraph")]
mod metrom_subgraph_schema {}

mod amm;
mod blocks;
mod metrom;

use std::time::Duration;

use metrom_commons::impl_subgraph_scalars;

impl_subgraph_scalars!(
    amm_subgraph_schema,
    blocks_subgraph_schema,
    metrom_subgraph_schema
);

#[cfg(test)]
pub use metrom::MockMetromSubgraph;

pub use amm::{
    AmmSubgraph, AmmSubgraphClient, FetchInitialCampaignPositionsError, FetchPoolTickAtBlockError,
    FetchPoolUpdatesInRangeError,
};

#[cfg(test)]
pub use amm::MockAmmSubgraph;

pub use blocks::{BlocksSubgraph, BlocksSubgraphClient, FetchBlockAtError, FetchLatestBlockError};

#[cfg(test)]
pub use blocks::MockBlocksSubgraph;

pub use metrom::{
    FetchMetromDeploymentBlockError, FetchNewCampaignsInRangeError, MetromSubgraph,
    MetromSubgraphClient,
};

const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(10);
const SUBGRAPH_MAX_RPS: u32 = 3;
const SUBGRAPH_PAGE_SIZE: i32 = 100;
