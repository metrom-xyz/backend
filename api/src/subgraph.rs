pub mod concentrated_liquidity_amm;
pub mod metrom;

use std::time::Duration;

const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
const SUBGRAPH_MAX_RPS: u32 = 3;
const SUBGRAPH_PAGE_SIZE: i32 = 1000;
