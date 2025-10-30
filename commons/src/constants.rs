use std::time::Duration;

use alloy::primitives::{I256, U256, ruint};

pub const U256_1_000_000: U256 = ruint::uint!(1_000_000_U256);
pub const I256_1_000_000: I256 = I256::from_raw(U256_1_000_000);
pub const U256_Q32: U256 = ruint::uint!(4_294_967_296_U256);
pub const U32_1_000_000: u32 = 1_000_000;
pub const U256_RAY: U256 = ruint::uint!(1_000_000_000_000_000_000_000_000_000_U256);
pub const U256_WAD: U256 = ruint::uint!(1_000_000_000_000_000_000_U256);
pub const U256_PPM_TO_WAD_MULTIPLIER: U256 = ruint::uint!(1_000_000_000_000_U256);
pub const F64_WAD: f64 = 1_000_000_000_000_000_000.0;

// retry related

pub const RETRY_POLICY_MIN_RETRY_BOUND_SECONDS: Duration = Duration::from_secs(1);
pub const RETRY_POLICY_MAX_RETRY_BOUND_SECONDS: Duration = Duration::from_secs(2);
pub const RETRY_POLICY_MAX_TOTAL_DURATION_SECONDS: Duration = Duration::from_secs(10);
