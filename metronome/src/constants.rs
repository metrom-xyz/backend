use std::time::Duration;

use alloy::primitives::{address, Address, U256};

// misc (units etc)

pub static ONE_MILLION: U256 = ruint::uint!(1_000_000_U256);
pub static DEFAULT_BLACKLISTED_ADDRESSES: [Address; 2] = [
    address!("0000000000000000000000000000000000000000"),
    address!("000000000000000000000000000000000000dead"),
];

pub const MAX_WHITELIST_LENGTH: usize = 20;
pub const MAX_BLACKLIST_LENGTH: usize = 20;

pub const MAX_LIQUITY_V2_COLLATERALS_FILTER_LENGTH: usize = 10;

// microservice related (timeouts, rps etc)

pub const DATA_MANAGER_TIMEOUT: Duration = Duration::from_secs(10);
pub const DATA_MANAGER_MAX_RPS: u32 = 5;

pub const RESOLVER_TIMEOUT: Duration = Duration::from_secs(20);

pub const SUBGRAPH_TIMEOUT: Duration = Duration::from_secs(30);
pub const SUBGRAPH_MAX_RPS: u32 = 3;
pub const SUBGRAPH_PAGE_SIZE: i32 = 500;

// s3 related

pub const MAX_SPECIFICATION_LENGTH: i64 = 5120; // 5 kibibytes
pub const S3_MAX_RPS: u32 = 5;

// db related

pub const DB_MAX_RECORDS_CHUNK_SIZE: usize = 200;
pub const CAMPAIGNS_CHECKPOINT_ID: i32 = 1;
