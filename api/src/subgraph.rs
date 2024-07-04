#[cynic::schema("amm-subgraph")]
mod amm_subgraph_schema {}

#[cynic::schema("metrom-subgraph")]
mod metrom_subgraph_schema {}

mod amm;
mod metrom;

use std::time::Duration;

use metrom_commons::impl_subgraph_scalars;

impl_subgraph_scalars!(amm_subgraph_schema, metrom_subgraph_schema);

pub use amm::AmmSubgraphClient;
pub use metrom::{MetromSubgraphClient, OrderDirection};

const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
const SUBGRAPH_MAX_RPS: u32 = 3;
