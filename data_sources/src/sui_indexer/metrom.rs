use std::collections::HashSet;

use alloy::primitives::B256;
use anyhow::Context;
use chrono::NaiveDateTime;
use deadpool_postgres::Pool;
use metrom_commons::{
    db::DbConnectError,
    types::{BlockNumberAndTimestamp, address::Address, distributable::Distributable},
};
use tokio_postgres::types::Type;

use crate::{
    sui_indexer::utils::check_indexer_ready,
    traits::{
        DataSource,
        metrom::{
            ActivitiesPayload, Activity, ActivityTransaction, ActivityTransactionId, ClaimReward,
            DataHash, IndexedCampaign, MetromDataSource, WhitelistedToken,
        },
    },
};

pub struct MetromSuiIndexerClient {
    chain_id: i32,
    pool: Pool,
}

impl MetromSuiIndexerClient {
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

fn activity_id(tx_digest: Vec<u8>, event_seq: i64) -> Vec<u8> {
    let mut id = tx_digest;
    id.extend_from_slice(&event_seq.to_be_bytes());
    id
}

#[async_trait::async_trait]
impl DataSource for MetromSuiIndexerClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_indexer_ready(&self.pool, timestamp).await
    }
}

#[async_trait::async_trait]
impl MetromDataSource for MetromSuiIndexerClient {
    async fn fetch_metrom_deployment_block(&self) -> anyhow::Result<BlockNumberAndTimestamp> {
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT
                    t.\"timestamp\",
                    t.checkpoint_sequence_number
                FROM metroms m
                    JOIN transactions t ON m.chain_id = t.chain_id
                        AND m.initialization_tx_digest = t.tx_digest
                WHERE m.chain_id = $1",
                &[&self.chain_id],
            )
            .await
            .with_context(|| format!("No Metrom instance for chain with id {}", self.chain_id))?;

        Ok(BlockNumberAndTimestamp {
            number: row.try_get("checkpoint_sequence_number")?,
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
            .await?
            .query_typed(
                "SELECT
                    c.id,
                    c.creation_timestamp,
                    c.\"from\",
                    c.\"to\",
                    c.kind,
                    c.\"data\",
                    c.specification_hash,
                    c.reward_token,
                    c.reward_amount
                FROM rewards_campaigns c
                    JOIN transactions t ON c.chain_id = t.chain_id
                        AND c.creation_tx_digest = t.tx_digest
                WHERE c.chain_id = $1
                    AND t.checkpoint_sequence_number > $2
                    AND t.checkpoint_sequence_number <= $3",
                &[
                    (&self.chain_id, Type::INT4),
                    (&from_block, Type::INT8),
                    (&to_block, Type::INT8),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch reward campaigns in chain with id {}",
                    self.chain_id
                )
            })?;

        let mut indexed_campaigns: Vec<IndexedCampaign> = Vec::with_capacity(rows.len());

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
                    asset: row.try_get("reward_token")?,
                    amount: row.try_get("reward_amount")?,
                    remaining: row.try_get("reward_amount")?,
                }],
            });
        }

        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "SELECT
                    c.id,
                    c.creation_timestamp,
                    c.\"from\",
                    c.\"to\",
                    c.kind,
                    c.\"data\",
                    c.specification_hash,
                    c.points
                FROM points_campaigns c
                    JOIN transactions t ON c.chain_id = t.chain_id
                        AND c.creation_tx_digest = t.tx_digest
                WHERE c.chain_id = $1
                    AND t.checkpoint_sequence_number > $2
                    AND t.checkpoint_sequence_number <= $3",
                &[
                    (&self.chain_id, Type::INT4),
                    (&from_block, Type::INT8),
                    (&to_block, Type::INT8),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch point campaigns in chain with id {}",
                    self.chain_id
                )
            })?;

        for row in rows {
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
                    asset: Address::ZERO_B256,
                    amount: row.try_get("points")?,
                    remaining: row.try_get("points")?,
                }],
            });
        }

        Ok(indexed_campaigns)
    }

    async fn fetch_whitelisted_reward_tokens(&self) -> anyhow::Result<Vec<WhitelistedToken>> {
        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "SELECT token, minimum_rate
                FROM whitelisted_reward_tokens
                WHERE chain_id = $1
                AND minimum_rate > 0",
                &[(&self.chain_id, Type::INT4)],
            )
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
                address: row.try_get("token")?,
                minimum_rate: row.try_get("minimum_rate")?,
            });
        }

        Ok(out)
    }

    async fn fetch_whitelisted_fee_tokens(&self) -> anyhow::Result<Vec<WhitelistedToken>> {
        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "SELECT token, minimum_rate FROM whitelisted_fee_tokens WHERE chain_id = $1",
                &[(&self.chain_id, Type::INT4)],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch whitelisted fee tokens in chain with id {}",
                    self.chain_id
                )
            })?;

        let mut out = vec![];
        for row in rows.into_iter() {
            out.push(WhitelistedToken {
                address: row.try_get("token")?,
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
            .await?
            .query_typed(
                "SELECT
                    c.tx_digest,
                    c.event_seq,
                    t.\"timestamp\" AS transaction_timestamp,
                    c.campaign_id
                FROM create_rewards_campaign_events c
                    JOIN transactions t ON c.chain_id = t.chain_id
                        AND c.tx_digest = t.tx_digest
                WHERE c.chain_id = $1
                    AND t.sender = $2
                    AND t.\"timestamp\" > $3
                    AND t.\"timestamp\" <= $4",
                &[
                    (&self.chain_id, Type::INT4),
                    (&address, Type::BYTEA),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch created reward campaigns info in chain with id {}",
                    self.chain_id
                )
            })?;

        for row in rows.into_iter() {
            let tx_digest: Vec<u8> = row.try_get("tx_digest")?;
            activities.push(Activity {
                id: activity_id(tx_digest.clone(), row.try_get("event_seq")?).into(),
                transaction: ActivityTransaction {
                    id: ActivityTransactionId::B256(B256::from_slice(&tx_digest)),
                    timestamp: row.try_get("transaction_timestamp")?,
                },
                payload: ActivitiesPayload::CreateCampaign(row.try_get("campaign_id")?),
            })
        }

        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "SELECT
                    c.tx_digest,
                    c.event_seq,
                    t.\"timestamp\" AS transaction_timestamp,
                    c.campaign_id
                FROM create_points_campaign_events c
                    JOIN transactions t ON c.chain_id = t.chain_id
                        AND c.tx_digest = t.tx_digest
                WHERE c.chain_id = $1
                    AND t.sender = $2
                    AND t.\"timestamp\" > $3
                    AND t.\"timestamp\" <= $4",
                &[
                    (&self.chain_id, Type::INT4),
                    (&address, Type::BYTEA),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch created points campaigns info in chain with id {}",
                    self.chain_id
                )
            })?;

        for row in rows.into_iter() {
            let tx_digest: Vec<u8> = row.try_get("tx_digest")?;
            activities.push(Activity {
                id: activity_id(tx_digest.clone(), row.try_get("event_seq")?).into(),
                transaction: ActivityTransaction {
                    id: ActivityTransactionId::B256(B256::from_slice(&tx_digest)),
                    timestamp: row.try_get("transaction_timestamp")?,
                },
                payload: ActivitiesPayload::CreateCampaign(row.try_get("campaign_id")?),
            })
        }

        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "SELECT
                    c.tx_digest,
                    c.event_seq,
                    t.\"timestamp\" AS transaction_timestamp,
                    c.token,
                    c.amount,
                    c.receiver
                FROM claim_events c
                    JOIN transactions t ON c.chain_id = t.chain_id
                        AND c.tx_digest = t.tx_digest
                WHERE c.chain_id = $1
                    AND t.sender = $2
                    AND t.\"timestamp\" > $3
                    AND t.\"timestamp\" <= $4",
                &[
                    (&self.chain_id, Type::INT4),
                    (&address, Type::BYTEA),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch claim events in chain with id {}",
                    self.chain_id
                )
            })?;

        for row in rows.into_iter() {
            let tx_digest: Vec<u8> = row.try_get("tx_digest")?;
            activities.push(Activity {
                id: activity_id(tx_digest.clone(), row.try_get("event_seq")?).into(),
                transaction: ActivityTransaction {
                    id: ActivityTransactionId::B256(B256::from_slice(&tx_digest)),
                    timestamp: row.try_get("transaction_timestamp")?,
                },
                payload: ActivitiesPayload::ClaimReward(ClaimReward {
                    token_address: row.try_get("token")?,
                    amount: row.try_get("amount")?,
                    receiver: row.try_get("receiver")?,
                }),
            })
        }

        Ok(activities)
    }

    async fn fetch_campaign_ids_by_owners(
        &self,
        addresses: Vec<Address>,
    ) -> anyhow::Result<Vec<B256>> {
        let mut ids = vec![];

        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "SELECT campaign_id FROM create_rewards_campaign_events WHERE chain_id = $1 AND \"owner\" = ANY($2)",
                &[(&self.chain_id, Type::INT4), (&addresses, Type::BYTEA_ARRAY)],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch rewards campaign ids in chain with id {} created by addresses",
                    self.chain_id
                )
            })?;

        for row in rows.into_iter() {
            ids.push(row.try_get("campaign_id")?);
        }

        let rows = self
            .pool
            .get()
            .await?
            .query_typed(
                "SELECT campaign_id FROM create_points_campaign_events WHERE chain_id = $1 AND \"owner\" = ANY($2)",
                &[(&self.chain_id, Type::INT4), (&addresses, Type::BYTEA_ARRAY)],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch points campaign ids in chain with id {} created by addresses",
                    self.chain_id,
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
            .await?
            .query_typed(
                "SELECT t.\"timestamp\", e.data_hash
                FROM distribute_reward_events e
                    JOIN transactions t ON e.chain_id = t.chain_id
                        AND e.tx_digest = t.tx_digest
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
            .await?
            .query_typed(
                "SELECT DISTINCT(receiver) FROM claim_events WHERE chain_id = $1",
                &[(&self.chain_id, Type::INT4)],
            )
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
