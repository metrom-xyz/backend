use std::{num::NonZeroU32, sync::Arc};

use alloy::primitives::U64;
use anyhow::Context;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};

pub type SharedRateLimiter = Arc<DefaultDirectRateLimiter>;

pub fn build_rate_limiter(max_rps: u32) -> SharedRateLimiter {
    let quota = Quota::per_second(NonZeroU32::new(max_rps.max(1)).unwrap());
    Arc::new(RateLimiter::direct(quota))
}

pub fn native_u64_to_wrapped_u64(value: u64) -> anyhow::Result<U64> {
    value.try_into().context("Could not convert u64 to U64")
}

pub fn get_instruction_id(slot: u64, index: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(12);
    out.extend_from_slice(&slot.to_be_bytes());
    out.extend_from_slice(&index.to_be_bytes());
    out
}
