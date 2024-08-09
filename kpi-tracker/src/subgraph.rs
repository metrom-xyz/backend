#[cynic::schema("amm-subgraph")]
mod amm_subgraph_schema {}

mod amm;

use std::time::Duration;

use metrom_commons::impl_subgraph_scalars;

impl_subgraph_scalars!(amm_subgraph_schema);

pub use amm::{AmmSubgraphClient, FetchLatestIndexedBlockError, FetchPoolsError, Pool, Token};

const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
const SUBGRAPH_MAX_RPS: u32 = 3;
const SUBGRAPH_PAGE_SIZE: i32 = 1000;
