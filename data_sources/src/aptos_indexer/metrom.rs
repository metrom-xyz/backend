use std::collections::{HashMap, HashSet, hash_map::Entry};

use alloy::primitives::B256;
use anyhow::Context;
use chrono::NaiveDateTime;
use deadpool_postgres::Pool;
use metrom_commons::{
    db::DbConnectError,
    types::{BlockNumberAndTimestamp, address::Address, distributable::Distributable},
};
use tokio_postgres::types::Type;
use tracing::Instrument;

use crate::{
    aptos_indexer::utils::{check_indexer_ready, wrapped_u64_to_native},
    traits::{
        DataSource,
        metrom::{
            ActivitiesPayload, Activity, ActivityTransaction, ActivityTransactionId, ClaimReward,
            DataHash, IndexedCampaign, MetromDataSource, WhitelistedToken,
        },
    },
};

pub struct MetromAptosIndexerClient {
    chain_id: i32,
    pool: Pool,
}

impl MetromAptosIndexerClient {
    pub async fn new(
        chain_id: i32,
        connection_string: String,
        ca_certificate_path: Option<String>,
    ) -> Result<Self, DbConnectError> {
        Ok(Self {
            chain_id,
            pool: metrom_commons::db::connect(connection_string, ca_certificate_path, 1).await?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for MetromAptosIndexerClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_indexer_ready(self.chain_id, &self.pool, timestamp).await
    }
}

#[async_trait::async_trait]
impl MetromDataSource for MetromAptosIndexerClient {
    async fn fetch_metrom_deployment_block(&self) -> anyhow::Result<BlockNumberAndTimestamp> {
        let row = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_one(
                "SELECT
                    t.timestamp,
                    t.block_number
                FROM metroms m
                    JOIN transactions t ON m.chain_id = t.chain_id
                        AND m.transaction_version = t.version
                WHERE m.chain_id = $1",
                &[&self.chain_id],
            )
            .in_current_span()
            .await
            .with_context(|| format!("No Metrom instance for chain with id {}", self.chain_id))?;

        Ok(BlockNumberAndTimestamp {
            number: wrapped_u64_to_native(row.try_get("block_number")?) as i64,
            timestamp: row.try_get("timestamp")?,
        })
    }

    async fn fetch_new_campaigns_in_blocks_range(
        &self,
        from_block: i64,
        to_block: i64,
    ) -> anyhow::Result<Vec<IndexedCampaign>> {
        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT
                    c.id,
                    c.creation_timestamp,
                    c.from,
                    c.to,
                    c.kind,
                    c.data,
                    c.specification_hash,
                    r.token_address AS reward_token_address,
                    r.amount AS reward_amount
                FROM rewards_campaigns c
                    JOIN rewards r ON c.chain_id = r.chain_id
                        AND c.id = r.campaign_id
                WHERE c.chain_id = $1
                    AND c.creation_block_number > $2
                    AND c.creation_block_number <= $3",
                &[
                    (&self.chain_id, Type::INT4),
                    (&from_block, Type::INT8),
                    (&to_block, Type::INT8),
                ],
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch reward campaigns in chain with id {}",
                    self.chain_id
                )
            })?;

        let mut reward_campaigns: HashMap<B256, IndexedCampaign> = HashMap::new();

        for row in rows.into_iter() {
            let id: B256 = row.try_get("id")?;

            match reward_campaigns.entry(id) {
                Entry::Vacant(entry) => {
                    let kind: i32 = row.try_get("kind")?;
                    let data: Vec<u8> = row.try_get("data")?;

                    entry.insert(IndexedCampaign {
                        id,
                        created_at: row.try_get("creation_timestamp")?,
                        from: row.try_get("from")?,
                        to: row.try_get("to")?,
                        kind: kind as u32,
                        data: data.into(),
                        specification_hash: row.try_get("specification_hash")?,
                        distributables: vec![Distributable {
                            asset: Some(row.try_get("reward_token_address")?),
                            amount: row.try_get("reward_amount")?,
                        }],
                    });
                }
                Entry::Occupied(entry) => {
                    let campaign = entry.into_mut();
                    if campaign
                        .distributables
                        .first()
                        .is_some_and(|distributable| distributable.asset.is_none())
                    {
                        anyhow::bail!(
                            "Tried to add a token reward to a points campaign with id {id}"
                        )
                    }
                    campaign.distributables.push(Distributable {
                        asset: Some(row.try_get("reward_token_address")?),
                        amount: row.try_get("reward_amount")?,
                    });
                }
            }
        }

        let mut indexed_campaigns: Vec<IndexedCampaign> = reward_campaigns.into_values().collect();

        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT
                    id,
                    creation_timestamp,
                    \"from\",
                    \"to\",
                    kind,
                    \"data\",
                    specification_hash,
                    points
                FROM points_campaigns
                WHERE chain_id = $1
                    AND creation_block_number > $2
                    AND creation_block_number <= $3",
                &[
                    (&self.chain_id, Type::INT4),
                    (&from_block, Type::INT8),
                    (&to_block, Type::INT8),
                ],
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch point campaigns in chain with id {}",
                    self.chain_id
                )
            })?;

        for row in rows.into_iter() {
            let kind: i32 = row.try_get("kind")?;
            let data: Vec<u8> = row.try_get("data")?;

            indexed_campaigns.push(IndexedCampaign {
                id: row.try_get("id")?,
                created_at: row.try_get("creation_timestamp")?,
                from: row.try_get("from")?,
                to: row.try_get("to")?,
                kind: kind as u32,
                data: data.into(),
                specification_hash: row.try_get("specification_hash")?,
                distributables: vec![Distributable {
                    asset: None,
                    amount: row.try_get("points")?,
                }],
            });
        }

        Ok(indexed_campaigns)
    }

    async fn fetch_whitelisted_reward_tokens(&self) -> anyhow::Result<Vec<WhitelistedToken>> {
        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT \"address\", minimum_rate FROM whitelisted_reward_tokens WHERE chain_id = $1",
                &[(&self.chain_id, Type::INT4)],
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch whitelisted reward tokens in chain with id {}",
                    self.chain_id
                )
            })?;

        let mut out = vec![];
        for row in rows.into_iter() {
            out.push(WhitelistedToken {
                address: row.try_get("address")?,
                minimum_rate: row.try_get("minimum_rate")?,
            });
        }

        Ok(out)
    }

    async fn fetch_whitelisted_fee_tokens(&self) -> anyhow::Result<Vec<WhitelistedToken>> {
        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT \"address\", minimum_rate FROM whitelisted_feetokens WHERE chain_id = $1",
                &[(&self.chain_id, Type::INT4)],
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch whitelisted reward tokens in chain with id {}",
                    self.chain_id
                )
            })?;

        let mut out = vec![];
        for row in rows.into_iter() {
            out.push(WhitelistedToken {
                address: row.try_get("address")?,
                minimum_rate: row.try_get("minimum_rate")?,
            });
        }

        Ok(out)
    }

    async fn fetch_activities(
        &self,
        address: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Activity>> {
        let mut activities = vec![];

        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT
                    c.id,
                    c.transaction_version,
                    t.timestamp AS transaction_timestamp,
                    c.campaign_id
                FROM create_rewards_campaign_events c
                    JOIN transactions t on c.chain_id = t.chain_id
                        AND c.transaction_version = t.version
                WHERE c.chain_id = $1
                    AND t.from = $2
                    AND t.timestamp > $3
                    AND t.timestamp <= $4",
                &[
                    (&self.chain_id, Type::INT4),
                    (&address, Type::BYTEA),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch created reward campaigns info in chain with id {}",
                    self.chain_id
                )
            })?;

        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id")?;
            activities.push(Activity {
                id: id.into(),
                transaction: ActivityTransaction {
                    id: ActivityTransactionId::Numeric(row.try_get("transaction_version")?),
                    timestamp: row.try_get("transaction_timestamp")?,
                },
                payload: ActivitiesPayload::CreateCampaign(row.try_get("campaign_id")?),
            })
        }

        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT
                    c.id,
                    c.transaction_version,
                    t.timestamp AS transaction_timestamp,
                    c.campaign_id
                FROM create_points_campaign_events c
                    JOIN transactions t on c.chain_id = t.chain_id
                        AND c.transaction_version = t.version
                WHERE c.chain_id = $1
                    AND t.from = $2
                    AND t.timestamp > $3
                    AND t.timestamp <= $4",
                &[
                    (&self.chain_id, Type::INT4),
                    (&address, Type::BYTEA),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch created points campaigns info in chain with id {}",
                    self.chain_id
                )
            })?;

        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id")?;
            activities.push(Activity {
                id: id.into(),
                transaction: ActivityTransaction {
                    id: ActivityTransactionId::Numeric(row.try_get("transaction_version")?),
                    timestamp: row.try_get("transaction_timestamp")?,
                },
                payload: ActivitiesPayload::CreateCampaign(row.try_get("campaign_id")?),
            })
        }

        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT
                    c.id,
                    c.transaction_version,
                    t.timestamp AS transaction_timestamp,
                    c.token_address,
                    c.amount,
                    c.receiver
                FROM claim_events c
                    JOIN transactions t on c.chain_id = t.chain_id
                        AND c.transaction_version = t.version
                WHERE c.chain_id = $1
                    AND t.from = $2
                    AND t.timestamp > $3
                    AND t.timestamp <= $4",
                &[
                    (&self.chain_id, Type::INT4),
                    (&address, Type::BYTEA),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch created points campaigns info in chain with id {}",
                    self.chain_id
                )
            })?;

        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id")?;
            activities.push(Activity {
                id: id.into(),
                transaction: ActivityTransaction {
                    id: ActivityTransactionId::Numeric(row.try_get("transaction_version")?),
                    timestamp: row.try_get("transaction_timestamp")?,
                },
                payload: ActivitiesPayload::ClaimReward(ClaimReward {
                    token_address: row.try_get("token_address")?,
                    amount: row.try_get("amount")?,
                    receiver: row.try_get("receiver")?,
                }),
            })
        }

        Ok(activities)
    }

    async fn fetch_campaign_ids_by_owner(&self, address: Address) -> anyhow::Result<Vec<B256>> {
        let mut ids = vec![];

        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT campaign_id FROM create_rewards_campaign_events WHERE chain_id = $1 AND \"owner\" = $2",
                &[(&self.chain_id, Type::INT4), (&address, Type::BYTEA)],
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch rewards campaign ids in chain with id {} created by address {}",
                    self.chain_id, address,
                )
            })?;

        for row in rows.into_iter() {
            ids.push(row.try_get("campaign_id")?);
        }

        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT campaign_id FROM create_points_campaign_events WHERE chain_id = $1 AND \"owner\" = $2",
                &[(&self.chain_id, Type::INT4), (&address, Type::BYTEA)],
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch points campaign ids in chain with id {} created by address {}",
                    self.chain_id, address,
                )
            })?;

        for row in rows.into_iter() {
            ids.push(row.try_get("campaign_id")?);
        }

        Ok(ids)
    }

    async fn fetch_data_hashes_in_range(
        &self,
        campaign_id: B256,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<DataHash>> {
        let mut hashes = vec![];

        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT t.\"timestamp\", e.data_hash
                FROM distribute_reward_events e
                    JOIN transactions t ON e.chain_id = t.chain_id
                        AND e.transaction_version = t.version
                WHERE e.chain_id = $1
                    AND e.campaign_id = $2
                    AND t.\"timestamp\" >= $3
                    AND t.\"timestamp\" < $4",
                &[
                    (&self.chain_id, Type::INT4),
                    (&campaign_id, Type::BYTEA),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch data hashes in range {} to {} in chain with id {}",
                    from, to, self.chain_id
                )
            })?;

        for row in rows.into_iter() {
            hashes.push(DataHash {
                timestamp: row.try_get("timestamp")?,
                data_hash: row.try_get("data_hash")?,
            });
        }

        Ok(hashes)
    }

    async fn fetch_claim_accounts(&self) -> anyhow::Result<HashSet<Address>> {
        let mut accounts = HashSet::new();

        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT DISTINCT(receiver) FROM claim_events WHERE chain_id = $1",
                &[(&self.chain_id, Type::INT4)],
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch claim accounts in chain with id {}",
                    self.chain_id
                )
            })?;

        for row in rows.into_iter() {
            accounts.insert(row.try_get("receiver")?);
        }

        Ok(accounts)
    }
}
