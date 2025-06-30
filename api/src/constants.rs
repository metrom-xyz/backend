use std::time::Duration;

pub const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
pub const SUBGRAPH_MAX_RPS: u32 = 3;
pub const SUBGRAPH_PAGE_SIZE: usize = 1000;

pub const MAX_APR: f64 = 100_000.0;
