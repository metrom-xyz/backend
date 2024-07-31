#[cynic::schema("amm-subgraph")]
mod amm_subgraph_schema {}

#[cynic::schema("blocks-subgraph")]
mod blocks_subgraph_schema {}

mod amm;
mod blocks;

use std::time::Duration;

use metrom_commons::impl_subgraph_scalars;

impl_subgraph_scalars!(amm_subgraph_schema);
impl_subgraph_scalars!(blocks_subgraph_schema);

pub use amm::{AmmSubgraphClient, Pool, Token, FetchPoolsError};
pub use blocks::{BlocksSubgraphClient, FetchLatestBlockError};

const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
const SUBGRAPH_MAX_RPS: u32 = 3;
const SUBGRAPH_PAGE_SIZE: i32 = 1000;
