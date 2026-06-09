use std::{collections::HashMap, str::FromStr, sync::Arc, time::Duration};

use anyhow::Context;
use chrono::Utc;
use governor::DefaultDirectRateLimiter;
use metrom_commons::types::address::Address;
use metrom_solana_indexer_sdk::utils::SharedRateLimiter;
use serde::Deserialize;
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_pubkey::Pubkey;
use tokio::time::sleep;

use crate::db::Db;

const DAS_BATCH: usize = 1000;

#[derive(Deserialize)]
struct GetAssetBatchResponse {
    result: Option<Vec<Option<DasAsset>>>,
}

#[derive(Deserialize)]
struct DasAsset {
    ownership: DasOwnership,
}

#[derive(Deserialize)]
struct DasOwnership {
    owner: String,
}

pub struct ChainRpc {
    pub rpc: Arc<RpcClient>,
    pub rate_limiter: SharedRateLimiter,
}

fn pubkey(address: &Address) -> anyhow::Result<Pubkey> {
    Ok(Pubkey::try_from(address.as_slice())?)
}

pub struct OwnerResolver {
    db: Db,
    chains: HashMap<i32, ChainRpc>,
    http: reqwest::Client,
    interval: Duration,
}

impl OwnerResolver {
    pub fn new(db: Db, chains: HashMap<i32, ChainRpc>, interval_seconds: u64) -> Self {
        Self {
            db,
            chains,
            http: reqwest::Client::new(),
            interval: Duration::from_secs(interval_seconds),
        }
    }

    pub async fn run(self) -> anyhow::Result<()> {
        tracing::info!(
            interval_secs = self.interval.as_secs(),
            "Owner resolver started"
        );
        loop {
            for (chain_id, chain) in &self.chains {
                if let Err(err) = self
                    .resolve_owners(*chain_id, &chain.rpc, &chain.rate_limiter)
                    .await
                {
                    tracing::error!(chain_id, ?err, "Owner resolution failed");
                }
            }
            sleep(self.interval).await;
        }
    }

    async fn resolve_owners(
        &self,
        chain_id: i32,
        rpc: &RpcClient,
        limiter: &DefaultDirectRateLimiter,
    ) -> anyhow::Result<()> {
        let positions = self.db.resolvable_positions(chain_id).await?;
        if positions.is_empty() {
            return Ok(());
        }

        let url = rpc.url();
        let mut owner_of: HashMap<Pubkey, Address> = HashMap::new();
        let mints: Vec<Pubkey> = positions
            .iter()
            .map(|p| pubkey(&p.mint))
            .collect::<anyhow::Result<_>>()?;
        for chunk in mints.chunks(DAS_BATCH) {
            limiter.until_ready().await;
            self.fetch_asset_owners(&url, chunk, &mut owner_of).await?;
        }

        limiter.until_ready().await;
        let slot = rpc.get_slot().await?;
        let now = Utc::now().naive_utc();
        let mut changed = 0usize;
        for position in &positions {
            let mint = pubkey(&position.mint)?;
            let Some(owner) = owner_of.get(&mint).copied() else {
                continue;
            };
            if owner != position.owner {
                self.db
                    .set_position_owner(chain_id, position.pool_id, position.id, owner, slot, now)
                    .await?;
                changed += 1;
            }
        }
        if changed > 0 {
            tracing::info!(
                chain_id,
                changed,
                total = positions.len(),
                "Resolved position owners"
            );
        }

        Ok(())
    }

    async fn fetch_asset_owners(
        &self,
        url: &str,
        mints: &[Pubkey],
        owner_of: &mut HashMap<Pubkey, Address>,
    ) -> anyhow::Result<()> {
        let ids: Vec<String> = mints.iter().map(|mint| mint.to_string()).collect();
        let body = serde_json::json!({
            "jsonrpc": "2.0",
            "id": "owner-resolver",
            "method": "getAssetBatch",
            "params": { "ids": ids },
        });

        let response: GetAssetBatchResponse =
            self.http.post(url).json(&body).send().await?.json().await?;
        let assets = response
            .result
            .context("getAssetBatch returned no result (is this a DAS-capable RPC?)")?;

        for (mint, asset) in mints.iter().zip(assets) {
            let Some(owner) = asset.and_then(|asset| Pubkey::from_str(&asset.ownership.owner).ok())
            else {
                continue;
            };
            owner_of.insert(*mint, Address::B256(owner.to_bytes().into()));
        }
        Ok(())
    }
}
