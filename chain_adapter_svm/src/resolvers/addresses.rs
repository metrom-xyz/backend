use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU32,
    sync::Arc,
};

use anchor_lang::prelude::Pubkey;
use anyhow::Context;
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use solana_client::nonblocking::rpc_client::RpcClient;

const GET_MULTIPLE_ACCOUNTS_CHUNK_SIZE: usize = 100;

pub struct AddressesResolver {
    chain_id: i32,
    rpc_client: Arc<RpcClient>,
    rate_limiter: DefaultDirectRateLimiter,
}

impl AddressesResolver {
    pub fn new(chain_id: i32, rpc_client: Arc<RpcClient>, max_rps: u32) -> Self {
        Self {
            chain_id,
            rpc_client,
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::new(max_rps).unwrap())),
        }
    }

    pub async fn resolve_is_contract(
        &self,
        pubkeys: HashSet<Pubkey>,
    ) -> anyhow::Result<HashMap<Pubkey, bool>> {
        if pubkeys.is_empty() {
            return Ok(HashMap::new());
        }

        let pubkeys: Vec<Pubkey> = pubkeys.into_iter().collect();
        let mut out = HashMap::with_capacity(pubkeys.len());

        for chunk in pubkeys.chunks(GET_MULTIPLE_ACCOUNTS_CHUNK_SIZE) {
            self.rate_limiter.until_ready().await;
            let accounts = self
                .rpc_client
                .get_multiple_accounts(chunk)
                .await
                .with_context(|| {
                    format!(
                        "Could not fetch accounts on chain with id {} for is-contract classification",
                        self.chain_id
                    )
                })?;

            for (pubkey, account) in chunk.iter().zip(accounts) {
                // missing accounts are treated as non-executable EOAs
                let is_contract = account.map(|a| a.executable).unwrap_or(false);
                out.insert(*pubkey, is_contract);
            }
        }

        Ok(out)
    }
}
