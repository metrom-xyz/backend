use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use alloy::primitives::B256;
use anyhow::Context;
use chrono::NaiveDateTime;
use futures::{StreamExt, TryFutureExt, stream::FuturesUnordered};
use metrom_commons::types::{address::Address, chain_type::ChainType};
use metrom_data_sources::traits::metrom as ds;
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_commons::{
    Activity, ActivityClaimReward, ActivityTransaction, ActivityTransactionId, ActivitiesPayload,
    DataHash, WhitelistedToken,
};
use moka::future::Cache;

fn activity_from_ds(a: ds::Activity) -> Activity {
    Activity {
        id: a.id,
        transaction: ActivityTransaction {
            id: match a.transaction.id {
                ds::ActivityTransactionId::B256(value) => ActivityTransactionId::B256(value),
                ds::ActivityTransactionId::B512(value) => ActivityTransactionId::B512(value),
                ds::ActivityTransactionId::Numeric(value) => ActivityTransactionId::Numeric(value),
            },
            timestamp: a.transaction.timestamp,
        },
        payload: match a.payload {
            ds::ActivitiesPayload::ClaimReward(c) => {
                ActivitiesPayload::ClaimReward(ActivityClaimReward {
                    token_address: c.token_address,
                    amount: c.amount,
                    receiver: c.receiver,
                })
            }
            ds::ActivitiesPayload::CreateCampaign(id) => ActivitiesPayload::CreateCampaign(id),
        },
    }
}

pub struct MetromResolver {
    chain_type: ChainType,
    chain_id: i32,
    data_sources: Arc<DataSourcesRegistry>,
    campaign_ids_by_owner_cache: Cache<Address, Arc<Vec<B256>>>,
    whitelisted_fee_tokens_cache: Cache<(), Arc<Vec<WhitelistedToken>>>,
    whitelisted_reward_tokens_cache: Cache<(), Arc<Vec<WhitelistedToken>>>,
    claim_accounts_cache: Cache<(), Arc<HashSet<Address>>>,
    activities_cache: Cache<(Address, NaiveDateTime, NaiveDateTime), Arc<Vec<Activity>>>,
    data_hashes_cache: Cache<(B256, NaiveDateTime, NaiveDateTime), Arc<Vec<DataHash>>>,
}

impl MetromResolver {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        chain_type: ChainType,
        chain_id: i32,
        data_sources: Arc<DataSourcesRegistry>,
        campaign_ids_by_owner_cache_ttl: Duration,
        whitelisted_tokens_cache_ttl: Duration,
        claim_accounts_cache_ttl: Duration,
        activities_cache_ttl: Duration,
        data_hashes_cache_ttl: Duration,
    ) -> Self {
        Self {
            chain_type,
            chain_id,
            data_sources,
            campaign_ids_by_owner_cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(campaign_ids_by_owner_cache_ttl)
                .build(),
            whitelisted_fee_tokens_cache: Cache::builder()
                .max_capacity(1)
                .time_to_live(whitelisted_tokens_cache_ttl)
                .build(),
            whitelisted_reward_tokens_cache: Cache::builder()
                .max_capacity(1)
                .time_to_live(whitelisted_tokens_cache_ttl)
                .build(),
            claim_accounts_cache: Cache::builder()
                .max_capacity(1)
                .time_to_live(claim_accounts_cache_ttl)
                .build(),
            activities_cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(activities_cache_ttl)
                .build(),
            data_hashes_cache: Cache::builder()
                .max_capacity(10000)
                .time_to_live(data_hashes_cache_ttl)
                .build(),
        }
    }

    fn data_source(&self) -> anyhow::Result<&dyn metrom_data_sources::traits::metrom::MetromDataSource> {
        self.data_sources
            .try_get_metrom(self.chain_type, self.chain_id)
            .with_context(|| {
                format!(
                    "No metrom data source for chain with type {} and id {}",
                    self.chain_type, self.chain_id
                )
            })
    }

    pub async fn resolve_whitelisted_fee_tokens(
        &self,
    ) -> anyhow::Result<Arc<Vec<WhitelistedToken>>> {
        if let Some(cached) = self.whitelisted_fee_tokens_cache.get(&()).await {
            return Ok(cached);
        }
        let tokens = self.data_source()?.fetch_whitelisted_fee_tokens().await?;
        let entry = Arc::new(
            tokens
                .into_iter()
                .map(|t| WhitelistedToken {
                    address: t.address,
                    minimum_rate: t.minimum_rate,
                })
                .collect::<Vec<_>>(),
        );
        self.whitelisted_fee_tokens_cache.insert((), entry.clone()).await;
        Ok(entry)
    }

    pub async fn resolve_whitelisted_reward_tokens(
        &self,
    ) -> anyhow::Result<Arc<Vec<WhitelistedToken>>> {
        if let Some(cached) = self.whitelisted_reward_tokens_cache.get(&()).await {
            return Ok(cached);
        }
        let tokens = self.data_source()?.fetch_whitelisted_reward_tokens().await?;
        let entry = Arc::new(
            tokens
                .into_iter()
                .map(|t| WhitelistedToken {
                    address: t.address,
                    minimum_rate: t.minimum_rate,
                })
                .collect::<Vec<_>>(),
        );
        self.whitelisted_reward_tokens_cache.insert((), entry.clone()).await;
        Ok(entry)
    }

    pub async fn resolve_claim_accounts(&self) -> anyhow::Result<Arc<HashSet<Address>>> {
        if let Some(cached) = self.claim_accounts_cache.get(&()).await {
            return Ok(cached);
        }
        let accounts = self.data_source()?.fetch_claim_accounts().await?;
        let entry = Arc::new(accounts);
        self.claim_accounts_cache.insert((), entry.clone()).await;
        Ok(entry)
    }

    pub async fn resolve_activities(
        &self,
        user: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Arc<Vec<Activity>>> {
        let key = (user, from, to);
        if let Some(cached) = self.activities_cache.get(&key).await {
            return Ok(cached);
        }
        let raw = self.data_source()?.fetch_activities(user, from, to).await?;
        let entry = Arc::new(raw.into_iter().map(activity_from_ds).collect::<Vec<_>>());
        self.activities_cache.insert(key, entry.clone()).await;
        Ok(entry)
    }

    pub async fn resolve_data_hashes_in_range(
        &self,
        campaign_id: B256,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Arc<Vec<DataHash>>> {
        let key = (campaign_id, from, to);
        if let Some(cached) = self.data_hashes_cache.get(&key).await {
            return Ok(cached);
        }
        let raw = self
            .data_source()?
            .fetch_data_hashes_in_range(campaign_id, from, to)
            .await?;
        let entry = Arc::new(
            raw.into_iter()
                .map(|h| DataHash {
                    timestamp: h.timestamp,
                    data_hash: h.data_hash,
                })
                .collect::<Vec<_>>(),
        );
        self.data_hashes_cache.insert(key, entry.clone()).await;
        Ok(entry)
    }

    pub async fn resolve_campaign_ids_by_owners(
        &self,
        owners: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, Arc<Vec<B256>>>> {
        if owners.is_empty() {
            return Ok(HashMap::new());
        }

        let mut resolved: HashMap<Address, Arc<Vec<B256>>> = HashMap::with_capacity(owners.len());
        let mut missing: Vec<Address> = Vec::new();
        for owner in owners {
            if let Some(cached) = self.campaign_ids_by_owner_cache.get(&owner).await {
                resolved.insert(owner, cached);
            } else {
                missing.push(owner);
            }
        }

        if missing.is_empty() {
            return Ok(resolved);
        }

        let data_source = self.data_source()?;

        let mut futures: FuturesUnordered<_> = missing
            .into_iter()
            .map(|owner| {
                data_source
                    .fetch_campaign_ids_by_owners(vec![owner])
                    .map_ok(move |ids| (owner, ids))
            })
            .collect();

        while let Some(result) = futures.next().await {
            let (owner, ids) = result
                .with_context(|| "Could not fetch campaign ids for an owner from the subgraph")?;
            let entry = Arc::new(ids);
            self.campaign_ids_by_owner_cache
                .insert(owner, entry.clone())
                .await;
            resolved.insert(owner, entry);
        }

        Ok(resolved)
    }
}
