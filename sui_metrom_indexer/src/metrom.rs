use std::{collections::HashSet, sync::Arc};

use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, NaiveDateTime};
use diesel::sql_types::{BigInt, Bytea, Integer, Nullable, Text, Timestamp};
use diesel_async::RunQueryDsl;
use metrom_chain_adapter_client::{ChainAdapterClient, Token};
use metrom_commons::types::address::Address;
use sui_indexer_alt_framework::{
    pipeline::{Processor, sequential::Handler},
    postgres::{Connection, Db},
    types::full_checkpoint_content::Checkpoint,
};

use crate::move_events::{self, MetromEvent};

pub struct TxMeta {
    pub tx_digest: Vec<u8>,
    pub checkpoint_sequence_number: i64,
    pub timestamp: NaiveDateTime,
    pub sender: Vec<u8>,
    pub event_seq: i64,
}

pub enum MetromRow {
    Initialize {
        tx: TxMeta,
    },
    CreateRewardsCampaign {
        tx: TxMeta,
        event: move_events::CreateRewardsCampaign,
        token: Token,
    },
    CreatePointsCampaign {
        tx: TxMeta,
        event: move_events::CreatePointsCampaign,
    },
    DistributeReward {
        tx: TxMeta,
        event: move_events::DistributeReward,
    },
    ClaimReward {
        tx: TxMeta,
        event: move_events::ClaimReward,
        token: Token,
    },
    SetMinimumRewardTokenRate {
        tx: TxMeta,
        event: move_events::SetMinimumRewardTokenRate,
        token: Token,
    },
    SetMinimumFeeTokenRate {
        tx: TxMeta,
        event: move_events::SetMinimumFeeTokenRate,
        token: Token,
    },
    AcceptCampaignOwnership {
        event: move_events::AcceptCampaignOwnership,
    },
}

pub struct MetromHandler {
    pub chain_id: i32,
    pub metrom_package_id: Address,
    pub chain_adapter_client: ChainAdapterClient,
}

impl MetromHandler {
    async fn fetch_token(&self, type_name: &str) -> Result<Token> {
        let address = move_events::coin_address(type_name)?;
        let address = Address::try_from(&address[..]).context("token address from bytes")?;
        let metadata = self
            .chain_adapter_client
            .fetch_tokens_metadata(HashSet::from([address]))
            .await
            .context("fetch token metadata from chain adapter")?;
        metadata
            .get(&address)
            .cloned()
            .ok_or_else(|| anyhow!("chain adapter returned no metadata for token {address:?}"))
    }
}

#[async_trait::async_trait]
impl Processor for MetromHandler {
    const NAME: &'static str = "sui_metrom";

    type Value = MetromRow;

    async fn process(&self, checkpoint: &Arc<Checkpoint>) -> Result<Vec<Self::Value>> {
        let mut rows = Vec::new();
        for event in move_events::iter_metrom_events(checkpoint, &self.metrom_package_id)? {
            let MetromEvent {
                tx_digest,
                checkpoint_sequence_number,
                timestamp,
                sender,
                event_seq,
                ..
            } = &event;

            let tx = TxMeta {
                tx_digest: tx_digest.clone(),
                checkpoint_sequence_number: *checkpoint_sequence_number,
                timestamp: *timestamp,
                sender: sender.clone(),
                event_seq: *event_seq,
            };

            let row = match event.name.as_str() {
                "Initialize" => MetromRow::Initialize { tx },
                "CreateRewardsCampaign" => {
                    let decoded: move_events::CreateRewardsCampaign = event.decode()?;
                    let token = self.fetch_token(&decoded.reward_token).await?;
                    MetromRow::CreateRewardsCampaign {
                        tx,
                        event: decoded,
                        token,
                    }
                }
                "CreatePointsCampaign" => {
                    let decoded: move_events::CreatePointsCampaign = event.decode()?;
                    MetromRow::CreatePointsCampaign { tx, event: decoded }
                }
                "DistributeReward" => {
                    let decoded: move_events::DistributeReward = event.decode()?;
                    MetromRow::DistributeReward { tx, event: decoded }
                }
                "ClaimReward" => {
                    let decoded: move_events::ClaimReward = event.decode()?;
                    let token = self.fetch_token(&decoded.token).await?;
                    MetromRow::ClaimReward {
                        tx,
                        event: decoded,
                        token,
                    }
                }
                "SetMinimumRewardTokenRate" => {
                    let decoded: move_events::SetMinimumRewardTokenRate = event.decode()?;
                    let token = self.fetch_token(&decoded.token).await?;
                    MetromRow::SetMinimumRewardTokenRate {
                        tx,
                        event: decoded,
                        token,
                    }
                }
                "SetMinimumFeeTokenRate" => {
                    let decoded: move_events::SetMinimumFeeTokenRate = event.decode()?;
                    let token = self.fetch_token(&decoded.token).await?;
                    MetromRow::SetMinimumFeeTokenRate {
                        tx,
                        event: decoded,
                        token,
                    }
                }
                "AcceptCampaignOwnership" => {
                    let decoded: move_events::AcceptCampaignOwnership = event.decode()?;
                    MetromRow::AcceptCampaignOwnership { event: decoded }
                }
                _ => continue,
            };

            rows.push(row);
        }

        Ok(rows)
    }
}

#[async_trait::async_trait]
impl Handler for MetromHandler {
    type Store = Db;
    type Batch = Vec<MetromRow>;

    fn batch(&self, batch: &mut Self::Batch, values: std::vec::IntoIter<Self::Value>) {
        batch.extend(values);
    }

    async fn commit<'a>(&self, batch: &Self::Batch, conn: &mut Connection<'a>) -> Result<usize> {
        let chain_id = self.chain_id;
        let package_id = self.metrom_package_id.as_slice();
        let mut affected = 0;

        for row in batch {
            match row {
                MetromRow::Initialize { tx } => {
                    upsert_transaction(conn, chain_id, tx).await?;
                    affected += diesel::sql_query(
                        "INSERT INTO metroms(chain_id, package_id, initialization_tx_digest)
                         VALUES ($1, $2, $3) ON CONFLICT (chain_id, package_id) DO NOTHING",
                    )
                    .bind::<Integer, _>(chain_id)
                    .bind::<Bytea, _>(package_id)
                    .bind::<Bytea, _>(&tx.tx_digest)
                    .execute(conn)
                    .await
                    .context("Could not process initialize event")?;

                    tracing::info!("Initialize event successfully processed");
                }
                MetromRow::CreateRewardsCampaign { tx, event, token } => {
                    upsert_transaction(conn, chain_id, tx).await?;
                    let reward_token = move_events::coin_address(&event.reward_token)?;
                    insert_token(conn, chain_id, &reward_token, token).await?;

                    let from = to_timestamp(event.from)?;
                    let to = to_timestamp(event.to)?;

                    diesel::sql_query(
                        "INSERT INTO rewards_campaigns(
                            chain_id,
                            id,
                            metrom_package_id,
                            creation_timestamp,
                            creation_tx_digest,
                            \"from\",
                            \"to\",
                            kind,
                            \"data\",
                            specification_hash,
                            reward_token,
                            reward_amount
                        )
                        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12::NUMERIC)
                        ON CONFLICT (chain_id, id) DO NOTHING",
                    )
                    .bind::<Integer, _>(chain_id)
                    .bind::<Bytea, _>(&event.id)
                    .bind::<Bytea, _>(package_id)
                    .bind::<Timestamp, _>(tx.timestamp)
                    .bind::<Bytea, _>(&tx.tx_digest)
                    .bind::<Timestamp, _>(from)
                    .bind::<Timestamp, _>(to)
                    .bind::<Integer, _>(event.kind as i32)
                    .bind::<Bytea, _>(&event.data)
                    .bind::<Nullable<Bytea>, _>(event.specification_hash.as_deref())
                    .bind::<Bytea, _>(&reward_token[..])
                    .bind::<Text, _>(event.reward_amount.to_string())
                    .execute(conn)
                    .await
                    .context("Could not insert rewards campaign entity")?;

                    affected += diesel::sql_query(
                        "INSERT INTO create_rewards_campaign_events(
                            chain_id,
                            tx_digest,
                            event_seq,
                            metrom_package_id,
                            campaign_id,
                            \"owner\",
                            creation_timestamp,
                            \"from\",
                            \"to\",
                            kind,
                            \"data\",
                            specification_hash,
                            reward_token,
                            reward_amount,
                            reward_fee
                        )
                        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14::NUMERIC, $15::NUMERIC)
                        ON CONFLICT (chain_id, tx_digest, event_seq) DO NOTHING",
                    )
                    .bind::<Integer, _>(chain_id)
                    .bind::<Bytea, _>(&tx.tx_digest)
                    .bind::<BigInt, _>(tx.event_seq)
                    .bind::<Bytea, _>(package_id)
                    .bind::<Bytea, _>(&event.id)
                    .bind::<Bytea, _>(&event.owner[..])
                    .bind::<Timestamp, _>(tx.timestamp)
                    .bind::<Timestamp, _>(from)
                    .bind::<Timestamp, _>(to)
                    .bind::<Integer, _>(event.kind as i32)
                    .bind::<Bytea, _>(&event.data)
                    .bind::<Nullable<Bytea>, _>(event.specification_hash.as_deref())
                    .bind::<Bytea, _>(&reward_token[..])
                    .bind::<Text, _>(event.reward_amount.to_string())
                    .bind::<Text, _>(event.reward_fee.to_string())
                    .execute(conn)
                    .await
                    .context("Could not insert create rewards campaign event entity")?;

                    tracing::info!("Create rewards campaign event successfully processed");
                }
                MetromRow::CreatePointsCampaign { tx, event } => {
                    upsert_transaction(conn, chain_id, tx).await?;

                    let from = to_timestamp(event.from)?;
                    let to = to_timestamp(event.to)?;

                    diesel::sql_query(
                        "INSERT INTO points_campaigns(
                            chain_id,
                            id,
                            metrom_package_id,
                            \"owner\",
                            creation_timestamp,
                            creation_tx_digest,
                            \"from\",
                            \"to\",
                            kind,
                            \"data\",
                            specification_hash,
                            points
                        )
                        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12::NUMERIC)
                        ON CONFLICT (chain_id, id) DO NOTHING",
                    )
                    .bind::<Integer, _>(chain_id)
                    .bind::<Bytea, _>(&event.id)
                    .bind::<Bytea, _>(package_id)
                    .bind::<Bytea, _>(&event.owner[..])
                    .bind::<Timestamp, _>(tx.timestamp)
                    .bind::<Bytea, _>(&tx.tx_digest)
                    .bind::<Timestamp, _>(from)
                    .bind::<Timestamp, _>(to)
                    .bind::<Integer, _>(event.kind as i32)
                    .bind::<Bytea, _>(&event.data)
                    .bind::<Nullable<Bytea>, _>(event.specification_hash.as_deref())
                    .bind::<Text, _>(event.points.to_string())
                    .execute(conn)
                    .await
                    .context("Could not insert points campaign entity")?;

                    affected += diesel::sql_query(
                        "INSERT INTO create_points_campaign_events(
                            chain_id,
                            tx_digest,
                            event_seq,
                            metrom_package_id,
                            campaign_id,
                            \"owner\",
                            creation_timestamp,
                            \"from\",
                            \"to\",
                            kind,
                            \"data\",
                            specification_hash,
                            points
                        )
                        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13::NUMERIC)
                        ON CONFLICT (chain_id, tx_digest, event_seq) DO NOTHING",
                    )
                    .bind::<Integer, _>(chain_id)
                    .bind::<Bytea, _>(&tx.tx_digest)
                    .bind::<BigInt, _>(tx.event_seq)
                    .bind::<Bytea, _>(package_id)
                    .bind::<Bytea, _>(&event.id)
                    .bind::<Bytea, _>(&event.owner[..])
                    .bind::<Timestamp, _>(tx.timestamp)
                    .bind::<Timestamp, _>(from)
                    .bind::<Timestamp, _>(to)
                    .bind::<Integer, _>(event.kind as i32)
                    .bind::<Bytea, _>(&event.data)
                    .bind::<Nullable<Bytea>, _>(event.specification_hash.as_deref())
                    .bind::<Text, _>(event.points.to_string())
                    .execute(conn)
                    .await
                    .context("Could not insert create points campaign event entity")?;

                    tracing::info!("Create points campaign event successfully processed");
                }
                MetromRow::DistributeReward { tx, event } => {
                    upsert_transaction(conn, chain_id, tx).await?;
                    affected += diesel::sql_query(
                        "INSERT INTO distribute_reward_events(
                            chain_id,
                            tx_digest,
                            event_seq,
                            metrom_package_id,
                            campaign_id,
                            \"root\",
                            data_hash
                        )
                        VALUES ($1, $2, $3, $4, $5, $6, $7)
                        ON CONFLICT (chain_id, tx_digest, event_seq) DO NOTHING",
                    )
                    .bind::<Integer, _>(chain_id)
                    .bind::<Bytea, _>(&tx.tx_digest)
                    .bind::<BigInt, _>(tx.event_seq)
                    .bind::<Bytea, _>(package_id)
                    .bind::<Bytea, _>(&event.campaign_id)
                    .bind::<Bytea, _>(&event.root)
                    .bind::<Bytea, _>(&event.data_hash)
                    .execute(conn)
                    .await
                    .context("Could not insert distribute reward event entity")?;

                    tracing::info!("Distribute rewards event successfully processed");
                }
                MetromRow::ClaimReward { tx, event, token } => {
                    upsert_transaction(conn, chain_id, tx).await?;
                    let token_address = move_events::coin_address(&event.token)?;
                    insert_token(conn, chain_id, &token_address, token).await?;
                    affected += diesel::sql_query(
                        "INSERT INTO claim_events(
                            chain_id,
                            tx_digest,
                            event_seq,
                            metrom_package_id,
                            campaign_id,
                            token,
                            amount,
                            receiver
                        )
                        VALUES ($1, $2, $3, $4, $5, $6, $7::NUMERIC, $8)
                        ON CONFLICT (chain_id, tx_digest, event_seq) DO NOTHING",
                    )
                    .bind::<Integer, _>(chain_id)
                    .bind::<Bytea, _>(&tx.tx_digest)
                    .bind::<BigInt, _>(tx.event_seq)
                    .bind::<Bytea, _>(package_id)
                    .bind::<Bytea, _>(&event.campaign_id)
                    .bind::<Bytea, _>(&token_address[..])
                    .bind::<Text, _>(event.amount.to_string())
                    .bind::<Bytea, _>(&event.receiver[..])
                    .execute(conn)
                    .await
                    .context("Could not insert claim reward event entity")?;

                    tracing::info!("Claim reward event successfully processed");
                }
                MetromRow::SetMinimumRewardTokenRate { tx, event, token } => {
                    upsert_transaction(conn, chain_id, tx).await?;
                    let token_address = move_events::coin_address(&event.token)?;
                    insert_token(conn, chain_id, &token_address, token).await?;
                    affected += diesel::sql_query(
                        "INSERT INTO whitelisted_reward_tokens(
                            chain_id,
                            metrom_package_id,
                            token,
                            minimum_rate
                        )
                        VALUES ($1, $2, $3, $4::NUMERIC)
                        ON CONFLICT (chain_id, metrom_package_id, token)
                        DO UPDATE SET minimum_rate = EXCLUDED.minimum_rate",
                    )
                    .bind::<Integer, _>(chain_id)
                    .bind::<Bytea, _>(package_id)
                    .bind::<Bytea, _>(&token_address[..])
                    .bind::<Text, _>(event.minimum_rate.to_string())
                    .execute(conn)
                    .await
                    .context("Could not upsert whitelisted reward token entity")?;

                    tracing::info!("Set minimum reward token rate event successfully processed");
                }
                MetromRow::SetMinimumFeeTokenRate { tx, event, token } => {
                    upsert_transaction(conn, chain_id, tx).await?;
                    let token_address = move_events::coin_address(&event.token)?;
                    insert_token(conn, chain_id, &token_address, token).await?;
                    affected += diesel::sql_query(
                        "INSERT INTO whitelisted_fee_tokens(
                            chain_id,
                            metrom_package_id,
                            token,
                            minimum_rate
                        )
                        VALUES ($1, $2, $3, $4::NUMERIC)
                        ON CONFLICT (chain_id, metrom_package_id, token)
                        DO UPDATE SET minimum_rate = EXCLUDED.minimum_rate",
                    )
                    .bind::<Integer, _>(chain_id)
                    .bind::<Bytea, _>(package_id)
                    .bind::<Bytea, _>(&token_address[..])
                    .bind::<Text, _>(event.minimum_rate.to_string())
                    .execute(conn)
                    .await
                    .context("Could not upsert whitelisted fee token entity")?;

                    tracing::info!("Set minimum fee token rate event successfully processed");
                }
                MetromRow::AcceptCampaignOwnership { event } => {
                    affected += diesel::sql_query(
                        "UPDATE points_campaigns SET \"owner\" = $1 WHERE chain_id = $2 AND id = $3",
                    )
                    .bind::<Bytea, _>(&event.owner[..])
                    .bind::<Integer, _>(chain_id)
                    .bind::<Bytea, _>(&event.campaign_id)
                    .execute(conn)
                    .await
                    .context("Could not update campaign ownership")?;

                    tracing::info!("Accept campaign ownership event successfully processed");
                }
            }
        }

        Ok(affected)
    }
}

async fn upsert_transaction(conn: &mut Connection<'_>, chain_id: i32, tx: &TxMeta) -> Result<()> {
    diesel::sql_query(
        "INSERT INTO transactions(
            chain_id,
            tx_digest,
            checkpoint_sequence_number,
            \"timestamp\",
            sender
        )
        VALUES ($1, $2, $3, $4, $5)
        ON CONFLICT (chain_id, tx_digest) DO NOTHING",
    )
    .bind::<Integer, _>(chain_id)
    .bind::<Bytea, _>(&tx.tx_digest)
    .bind::<BigInt, _>(tx.checkpoint_sequence_number)
    .bind::<Timestamp, _>(tx.timestamp)
    .bind::<Bytea, _>(&tx.sender)
    .execute(conn)
    .await
    .context("Could not upsert transaction")?;
    Ok(())
}

async fn insert_token(
    conn: &mut Connection<'_>,
    chain_id: i32,
    address: &[u8; 32],
    token: &Token,
) -> Result<()> {
    diesel::sql_query(
        "INSERT INTO tokens(chain_id, \"address\", symbol, \"name\", decimals) \
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT (chain_id, \"address\") DO NOTHING",
    )
    .bind::<Integer, _>(chain_id)
    .bind::<Bytea, _>(&address[..])
    .bind::<Text, _>(&token.symbol)
    .bind::<Text, _>(&token.name)
    .bind::<Integer, _>(token.decimals)
    .execute(conn)
    .await
    .context("Could not insert token")?;
    Ok(())
}

fn to_timestamp(seconds: u64) -> Result<NaiveDateTime> {
    Ok(DateTime::from_timestamp(seconds as i64, 0)
        .ok_or_else(|| anyhow!("Timestamp {seconds} out of range"))?
        .naive_utc())
}
