use std::{fs, io};

use async_trait::async_trait;
use chrono::NaiveDateTime;
use diesel::{prelude::*, upsert::excluded};
use diesel_async::{
    pooled_connection::{
        deadpool::{self, BuildError, PoolError},
        AsyncDieselConnectionManager, ManagerConfig,
    },
    scoped_futures::ScopedFutureExt,
    AsyncConnection, AsyncPgConnection, RunQueryDsl,
};
use futures::FutureExt;
use metrom_commons::types::{
    db_schema::{
        blacklisted_accounts, campaigns, checkpoints, claims, merkle_trees,
        ongoing_reward_assignments, pools, positions, rewards, whitelisted_accounts,
    },
    BigUint, BlacklistedAccount, Campaign, CampaignWithPool, Checkpoint, Claim, MerkleTree,
    OngoingRewardAssignment, Pool, Position, Reward, WhitelistedAccount,
};
use native_tls::{Certificate, TlsConnector};
use postgres_native_tls::MakeTlsConnector;
use thiserror::Error;

use crate::types::{DbConfig, IndexedCampaign};

#[derive(Error, Debug)]
pub enum ReadDbError {
    #[error("Could not get database connection")]
    Connect(#[source] PoolError),
    #[error("Could not fetch entities from the database")]
    Fetch(#[source] diesel::result::Error),
}

#[derive(Error, Debug)]
pub enum WriteDbError {
    #[error("Could not get database connection")]
    Connect(#[source] PoolError),
    #[error("Could not write to the database")]
    Write(#[source] diesel::result::Error),
}

struct IndexingAccumulator {
    pub valid_campaigns: usize,
    pub invalid_campaigns: usize,
    pub campaigns: Vec<Campaign>,
    pub pools: Vec<Pool>,
    pub rewards: Vec<Reward>,
    pub whitelisted_accounts: Vec<WhitelistedAccount>,
    pub blacklisted_accounts: Vec<BlacklistedAccount>,
}

#[async_trait]
pub trait MetromDb: Clone + Send + 'static {
    async fn get_chain_checkpoint(
        &self,
        chain_id: &BigUint,
    ) -> Result<Option<Checkpoint>, ReadDbError>;

    async fn advance_indexing(
        &self,
        chain_id: &BigUint,
        checkpoint_block: &BigUint,
        indexed_campaigns: Vec<IndexedCampaign>,
    ) -> Result<(usize, usize), WriteDbError>;

    async fn get_updatable_campaign_and_pools(
        &self,
        chain_id: &BigUint,
        update_time: &NaiveDateTime,
    ) -> Result<Vec<CampaignWithPool>, ReadDbError>;

    async fn get_campaign_rewards(&self, campaign: &Campaign) -> Result<Vec<Reward>, ReadDbError>;

    async fn get_campaign_positions(
        &self,
        campaign: &Campaign,
    ) -> Result<Vec<Position>, ReadDbError>;

    async fn update_campaign(
        &self,
        campaign: &Campaign,
        pool: &Pool,
        positions: &Vec<Position>,
        ongoing_reward_assignments: &Vec<OngoingRewardAssignment>,
    ) -> Result<(), WriteDbError>;

    async fn get_snapshottable_campaigns(
        &self,
        chain_id: &BigUint,
    ) -> Result<Vec<Campaign>, ReadDbError>;

    async fn get_campaign_ongoing_reward_assignments(
        &self,
        campaign: &Campaign,
    ) -> Result<Vec<OngoingRewardAssignment>, ReadDbError>;

    async fn update_snapshot(
        &self,
        time: NaiveDateTime,
        campaign: &Campaign,
        claims: Vec<Claim>,
        merkle_tree: Option<MerkleTree>,
    ) -> Result<(), WriteDbError>;
}

#[derive(Error, Debug)]
pub enum ConnectError {
    #[error("Could not read certificate file at the provided path")]
    ReadCertificateFile(#[source] io::Error),
    #[error("Could not load certificate")]
    LoadCertificate(#[source] native_tls::Error),
    #[error("Could not build TLS connector")]
    BuildTlsConnector(#[source] native_tls::Error),
    #[error("Could not build connection pool")]
    BuildConnectionPool(#[source] BuildError),
    #[error("Could not get connection from pool")]
    GetConnection(#[source] PoolError),
}

pub struct Db {
    connection_pool: deadpool::Pool<AsyncPgConnection>,
}

impl Clone for Db {
    fn clone(&self) -> Self {
        Self {
            connection_pool: self.connection_pool.clone(),
        }
    }
}

impl Db {
    pub async fn connect(db_config: &DbConfig) -> Result<Self, ConnectError> {
        let mut config = ManagerConfig::default();
        if let Some(ca_certificate_path) = &db_config.ca_certificate_path {
            let cert = fs::read(ca_certificate_path).map_err(ConnectError::ReadCertificateFile)?;
            let cert = Certificate::from_pem(&cert).map_err(ConnectError::LoadCertificate)?;
            let connector = TlsConnector::builder()
                .add_root_certificate(cert)
                .build()
                .map_err(ConnectError::BuildTlsConnector)?;
            let connector = MakeTlsConnector::new(connector);

            config.custom_setup = Box::new(move |url| {
                let connector = connector.clone();

                async {
                    let (client, connection) = tokio_postgres::connect(url, connector)
                        .await
                        .map_err(|e| ConnectionError::BadConnection(e.to_string()))?;
                    tokio::spawn(async move {
                        if let Err(e) = connection.await {
                            tracing::error!("Database connection: {e:?}");
                        }
                    });
                    AsyncPgConnection::try_from(client).await
                }
                .boxed()
            });
        }

        let pool = deadpool::Pool::builder(
            AsyncDieselConnectionManager::<AsyncPgConnection>::new_with_config(
                &db_config.connection_string,
                config,
            ),
        )
        .build()
        .map_err(ConnectError::BuildConnectionPool)?;
        let _ = pool.get().await.map_err(ConnectError::GetConnection)?;
        Ok(Self {
            connection_pool: pool,
        })
    }
}

#[async_trait]
impl MetromDb for Db {
    async fn get_chain_checkpoint(
        &self,
        chain_id: &BigUint,
    ) -> Result<Option<Checkpoint>, ReadDbError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(ReadDbError::Connect)?;
        Ok(checkpoints::table
            .find(chain_id)
            .select(Checkpoint::as_select())
            .first(&mut connection)
            .await
            .optional()
            .map_err(ReadDbError::Fetch)?)
    }

    async fn advance_indexing(
        &self,
        chain_id: &BigUint,
        checkpoint_block: &BigUint,
        indexed_campaigns: Vec<IndexedCampaign>,
    ) -> Result<(usize, usize), WriteDbError> {
        let accumulator = indexed_campaigns.into_iter().fold(
            IndexingAccumulator {
                valid_campaigns: 0,
                invalid_campaigns: 0,
                campaigns: vec![],
                pools: vec![],
                rewards: vec![],
                whitelisted_accounts: vec![],
                blacklisted_accounts: vec![],
            },
            |mut accumulator, indexed_campaign| {
                if indexed_campaign.campaign.valid {
                    accumulator.valid_campaigns += 1;
                } else {
                    accumulator.invalid_campaigns += 1;
                }

                accumulator.campaigns.push(indexed_campaign.campaign);
                accumulator.pools.push(indexed_campaign.pool);
                accumulator
                    .rewards
                    .extend(indexed_campaign.rewards.into_iter());
                accumulator
                    .whitelisted_accounts
                    .extend(indexed_campaign.whitelisted_accounts.into_iter());
                accumulator
                    .blacklisted_accounts
                    .extend(indexed_campaign.blacklisted_accounts.into_iter());

                accumulator
            },
        );

        self.connection_pool
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .transaction(|tx_connection| {
                async move {
                    diesel::insert_into(campaigns::table)
                        .values(accumulator.campaigns)
                        .on_conflict_do_nothing()
                        .execute(tx_connection)
                        .await?;
                    diesel::insert_into(pools::table)
                        .values(accumulator.pools)
                        .on_conflict_do_nothing()
                        .execute(tx_connection)
                        .await?;
                    diesel::insert_into(rewards::table)
                        .values(accumulator.rewards)
                        .on_conflict_do_nothing()
                        .execute(tx_connection)
                        .await?;
                    diesel::insert_into(whitelisted_accounts::table)
                        .values(accumulator.whitelisted_accounts)
                        .on_conflict_do_nothing()
                        .execute(tx_connection)
                        .await?;
                    diesel::insert_into(blacklisted_accounts::table)
                        .values(accumulator.blacklisted_accounts)
                        .on_conflict_do_nothing()
                        .execute(tx_connection)
                        .await?;

                    diesel::insert_into(checkpoints::table)
                        .values((
                            checkpoints::chain_id.eq(chain_id),
                            checkpoints::block_number.eq(checkpoint_block),
                        ))
                        .on_conflict(checkpoints::chain_id)
                        .do_update()
                        .set(checkpoints::block_number.eq(excluded(checkpoints::block_number)))
                        .execute(tx_connection)
                        .await?;
                    tracing::info!(block = %checkpoint_block, "Updated chain checkpointing block");

                    diesel::result::QueryResult::Ok(())
                }
                .scope_boxed()
            })
            .await
            .map_err(WriteDbError::Write)?;

        Ok((accumulator.valid_campaigns, accumulator.invalid_campaigns))
    }

    async fn get_updatable_campaign_and_pools(
        &self,
        chain_id: &BigUint,
        update_time: &NaiveDateTime,
    ) -> Result<Vec<CampaignWithPool>, ReadDbError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(ReadDbError::Connect)?;

        Ok(campaigns::table
            .inner_join(
                pools::table.on(campaigns::chain_id
                    .eq(pools::campaign_chain_id)
                    .and(campaigns::id.eq(pools::campaign_id))),
            )
            .filter(
                campaigns::chain_id
                    .eq(chain_id)
                    .and(campaigns::valid.eq(true))
                    .and(campaigns::from.le(update_time))
                    .and(
                        campaigns::updated_at
                            .is_null()
                            .or(campaigns::updated_at.lt(campaigns::to.nullable())),
                    ),
            )
            .select((Campaign::as_select(), Pool::as_select()))
            .load(&mut connection)
            .await
            .map_err(ReadDbError::Fetch)?)
    }

    async fn get_campaign_rewards(&self, campaign: &Campaign) -> Result<Vec<Reward>, ReadDbError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(ReadDbError::Connect)?;

        rewards::table
            .filter(
                rewards::chain_id
                    .eq(&campaign.chain_id)
                    .and(rewards::campaign_id.eq(&campaign.id)),
            )
            .select(Reward::as_select())
            .load(&mut connection)
            .await
            .map_err(ReadDbError::Fetch)
    }

    async fn get_campaign_positions(
        &self,
        campaign: &Campaign,
    ) -> Result<Vec<Position>, ReadDbError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(ReadDbError::Connect)?;

        positions::table
            .filter(
                positions::chain_id
                    .eq(&campaign.chain_id)
                    .and(positions::campaign_id.eq(&campaign.id)),
            )
            .select(Position::as_select())
            .load(&mut connection)
            .await
            .map_err(ReadDbError::Fetch)
    }

    async fn update_campaign(
        &self,
        campaign: &Campaign,
        pool: &Pool,
        updated_positions: &Vec<Position>,
        updated_ongoing_reward_assignments: &Vec<OngoingRewardAssignment>,
    ) -> Result<(), WriteDbError> {
        self.connection_pool
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .transaction(move |tx_connection| {
                async move {
                    diesel::insert_into(ongoing_reward_assignments::table)
                        .values(updated_ongoing_reward_assignments)
                        .on_conflict((
                            ongoing_reward_assignments::chain_id,
                            ongoing_reward_assignments::campaign_id,
                            ongoing_reward_assignments::account,
                            ongoing_reward_assignments::token,
                        ))
                        .do_update()
                        .set(
                            ongoing_reward_assignments::amount
                                .eq(ongoing_reward_assignments::amount
                                    + excluded(ongoing_reward_assignments::amount)),
                        )
                        .execute(tx_connection)
                        .await?;
                    tracing::debug!(
                        reward_assignments_amount = updated_ongoing_reward_assignments.len(),
                        "Reward assignments upserted into database"
                    );

                    diesel::insert_into(positions::table)
                        .values(updated_positions)
                        .on_conflict((positions::chain_id, positions::campaign_id, positions::id))
                        .do_update()
                        .set(positions::liquidity.eq(excluded(positions::liquidity)))
                        .execute(tx_connection)
                        .await?;
                    tracing::debug!(
                        positions_amount = updated_positions.len(),
                        "Positions upserted into database"
                    );

                    diesel::update(pools::table)
                        .filter(
                            pools::campaign_chain_id
                                .eq(&pool.campaign_chain_id)
                                .and(pools::campaign_id.eq(&pool.campaign_id))
                                .and(pools::address.eq(&pool.address)),
                        )
                        .set((pools::tick.eq(&pool.tick), pools::amm.eq(&pool.amm)))
                        .execute(tx_connection)
                        .await?;
                    tracing::debug!("Pool updated in the database");

                    diesel::update(campaigns::table)
                        .filter(
                            campaigns::chain_id
                                .eq(&campaign.chain_id)
                                .and(campaigns::id.eq(&campaign.id)),
                        )
                        .set(campaigns::updated_at.eq(&campaign.updated_at))
                        .execute(tx_connection)
                        .await?;
                    tracing::debug!("Campaign updated in the database");

                    diesel::result::QueryResult::Ok(())
                }
                .scope_boxed()
            })
            .await
            .map_err(WriteDbError::Write)
    }

    async fn get_snapshottable_campaigns(
        &self,
        chain_id: &BigUint,
    ) -> Result<Vec<Campaign>, ReadDbError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(ReadDbError::Connect)?;

        campaigns::table
            .filter(
                campaigns::chain_id.eq(chain_id).and(
                    (campaigns::valid
                        .eq(true)
                        .and(campaigns::updated_at.is_not_null())
                        .and(
                            campaigns::snapshotted_at
                                .is_null()
                                .or(campaigns::snapshotted_at.lt(campaigns::to.nullable())),
                        ))
                    .or(campaigns::valid
                        .eq(false)
                        .and(campaigns::snapshotted_at.is_null())),
                ),
            )
            .select(Campaign::as_select())
            .load(&mut connection)
            .await
            .map_err(|err| ReadDbError::Fetch(err))
    }

    async fn get_campaign_ongoing_reward_assignments(
        &self,
        campaign: &Campaign,
    ) -> Result<Vec<OngoingRewardAssignment>, ReadDbError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(ReadDbError::Connect)?;

        ongoing_reward_assignments::table
            .filter(
                ongoing_reward_assignments::chain_id
                    .eq(&campaign.chain_id)
                    .and(ongoing_reward_assignments::campaign_id.eq(&campaign.id)),
            )
            .select(OngoingRewardAssignment::as_select())
            .load(&mut connection)
            .await
            .map_err(ReadDbError::Fetch)
    }

    async fn update_snapshot(
        &self,
        snapshot_time: NaiveDateTime,
        campaign: &Campaign,
        updated_claims: Vec<Claim>,
        merkle_tree: Option<MerkleTree>,
    ) -> Result<(), WriteDbError> {
        self.connection_pool
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .transaction(move |tx_connection| {
                async move {
                    diesel::insert_into(claims::table)
                        .values(&updated_claims)
                        .on_conflict((
                            claims::chain_id,
                            claims::campaign_id,
                            claims::account,
                            claims::token,
                        ))
                        .do_update()
                        .set(claims::amount.eq(excluded(claims::amount)))
                        .execute(tx_connection)
                        .await?;
                    tracing::debug!(
                        claims_amount = updated_claims.len(),
                        "Claims upserted into database"
                    );

                    if let Some(merkle_tree) = merkle_tree {
                        diesel::insert_into(merkle_trees::table)
                            .values(&merkle_tree)
                            .on_conflict((merkle_trees::chain_id, merkle_trees::campaign_id))
                            .do_update()
                            .set(merkle_trees::data.eq(&merkle_tree.data))
                            .execute(tx_connection)
                            .await?;
                    }

                    let invalid_campaign_snapshotted_at = Some(snapshot_time);
                    diesel::update(campaigns::table)
                        .filter(
                            campaigns::chain_id
                                .eq(&campaign.chain_id)
                                .and(campaigns::id.eq(&campaign.id)),
                        )
                        .set(campaigns::snapshotted_at.eq(if campaign.valid {
                            &campaign.updated_at
                        } else {
                            &invalid_campaign_snapshotted_at
                        }))
                        .execute(tx_connection)
                        .await?;

                    if let Some(updated_at) = campaign.updated_at {
                        if updated_at == campaign.to {
                            // the campaign was finalized, we can AT LEAST remove the ongoing reward
                            // assignments as the claim have crystallized those

                            diesel::delete(ongoing_reward_assignments::table)
                                .filter(
                                    ongoing_reward_assignments::chain_id
                                        .eq(&campaign.chain_id)
                                        .and(
                                            ongoing_reward_assignments::campaign_id
                                                .eq(&campaign.id),
                                        ),
                                )
                                .execute(tx_connection)
                                .await?;
                        }
                    }

                    diesel::result::QueryResult::Ok(())
                }
                .scope_boxed()
            })
            .await
            .map_err(WriteDbError::Write)
    }
}

#[cfg(test)]
mockall::mock! {
    pub Db {}

    #[async_trait]
    impl MetromDb for Db {
        async fn get_chain_checkpoint(
            &self,
            chain_id: &BigUint,
        ) -> Result<Option<Checkpoint>, ReadDbError>;

        async fn advance_indexing(
            &self,
            chain_id: &BigUint,
            checkpoint_block: &BigUint,
            indexed_campaigns: Vec<IndexedCampaign>
        ) -> Result<(usize, usize), WriteDbError>;

        async fn get_updatable_campaign_and_pools(
            &self,
            chain_id: &BigUint,
            update_time: &NaiveDateTime,
        ) -> Result<Vec<CampaignWithPool>, ReadDbError>;

        async fn get_campaign_rewards(
            &self,
            campaign: &Campaign
        ) -> Result<Vec<Reward>, ReadDbError>;

        async fn get_campaign_positions(&self, campaign: &Campaign)
            -> Result<Vec<Position>, ReadDbError>;

        async fn update_campaign(
            &self,
            campaign: &Campaign,
            pool: &Pool,
            positions: &Vec<Position>,
            ongoing_reward_assignments: &Vec<OngoingRewardAssignment>
        ) -> Result<(), WriteDbError>;

        async fn get_snapshottable_campaigns(
            &self,
            chain_id: &BigUint,
        ) -> Result<Vec<Campaign>, ReadDbError>;

        async fn get_campaign_ongoing_reward_assignments(
            &self,
            campaign: &Campaign,
        ) -> Result<Vec<OngoingRewardAssignment>, ReadDbError>;

        async fn update_snapshot(
            &self,
            snapshot_time: NaiveDateTime,
            campaign: &Campaign,
            claims: Vec<Claim>,
            merkle_tree: Option<MerkleTree>
        ) -> Result<(), WriteDbError>;
    }

    impl Clone for Db {
        fn clone(&self) -> Self;
    }
}
