#[cynic::schema("amm-subgraph")]
mod amm_subgraph_schema {}

#[cynic::schema("metrom-subgraph")]
mod metrom_subgraph_schema {}

mod amm;
mod metrom;

use metrom_commons::impl_subgraph_scalars;

impl_subgraph_scalars!(amm_subgraph_schema, metrom_subgraph_schema);

pub use amm::AmmSubgraphClient;
pub use metrom::{MetromSubgraphClient, OrderDirection};
