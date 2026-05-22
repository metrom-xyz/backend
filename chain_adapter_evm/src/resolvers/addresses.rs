use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU32,
    sync::Arc,
};

use alloy::{
    primitives::{Address, Bytes},
    providers::Provider,
    rpc::client::BatchRequest,
};
use anyhow::Context;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};

use crate::types::contracts::RpcProvider;

/// EIP-7702 delegation indicator: `0xef0100 || <20-byte delegate>`. An account
/// with this code is still an EOA — `eth_getCode` only exposes the authorized
/// delegate target. Treat it as a non-contract so callers don't filter it out
/// alongside actual smart contracts.
const EIP_7702_DELEGATION_LEN: usize = 23;
const EIP_7702_DELEGATION_PREFIX: [u8; 3] = [0xef, 0x01, 0x00];

pub struct AddressesResolver {
    chain_id: i32,
    rate_limiter: DefaultDirectRateLimiter,
    rpc_provider: Arc<RpcProvider>,
    max_batch_call_size: u64,
}

impl AddressesResolver {
    pub fn new(
        chain_id: i32,
        rpc_provider: Arc<RpcProvider>,
        max_rps: u32,
        max_batch_call_size: u64,
    ) -> Self {
        Self {
            chain_id,
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::new(max_rps).unwrap())),
            rpc_provider,
            max_batch_call_size,
        }
    }

    pub async fn resolve_is_contract(
        &self,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, bool>> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        let addresses: Vec<Address> = addresses.into_iter().collect();
        let mut out = HashMap::with_capacity(addresses.len());

        for chunk in addresses.chunks(self.max_batch_call_size as usize) {
            let mut batch = BatchRequest::new(self.rpc_provider.client());
            let mut calls = Vec::with_capacity(chunk.len());
            for address in chunk {
                let call = batch
                    .add_call::<_, Bytes>("eth_getCode", &(*address, "latest"))
                    .with_context(|| {
                        format!(
                            "Could not add eth_getCode call for address {address} on chain with id {}",
                            self.chain_id
                        )
                    })?;
                calls.push((*address, call));
            }

            self.rate_limiter.until_ready().await;
            batch.send().await.with_context(|| {
                format!(
                    "Could not send eth_getCode batch on chain with id {}",
                    self.chain_id
                )
            })?;

            for (address, call) in calls {
                let code = call.await.with_context(|| {
                    format!(
                        "Could not fetch code for address {address} on chain with id {}",
                        self.chain_id
                    )
                })?;
                let is_7702_delegation = code.len() == EIP_7702_DELEGATION_LEN
                    && code.starts_with(&EIP_7702_DELEGATION_PREFIX);
                out.insert(address, !code.is_empty() && !is_7702_delegation);
            }
        }

        Ok(out)
    }
}
