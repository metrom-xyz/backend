#[cynic::schema("metrom-subgraph")]
mod metrom_subgraph_schema {}

mod metrom;

use std::time::Duration;

use metrom_commons::impl_subgraph_scalars;

impl_subgraph_scalars!(metrom_subgraph_schema);

pub use metrom::{
    ActivitiesPayload, FetchActivitiesError, FetchCampaignIdsByOwnerError,
    FetchWhitelistedRewardTokensError, MetromSubgraphClient,
};

const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
const SUBGRAPH_MAX_RPS: u32 = 3;
const SUBGRAPH_PAGE_SIZE: i32 = 1000;
