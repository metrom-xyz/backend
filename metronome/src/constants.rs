use std::time::Duration;

pub const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(10);
pub const SUBGRAPH_MAX_RPS: u32 = 3;
pub const SUBGRAPH_PAGE_SIZE: i32 = 100;
