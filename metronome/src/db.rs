use std::{fmt::Debug, fs, io};

use chrono::NaiveDateTime;
use diesel::{
    dsl::{exists, max},
    prelude::*,
    upsert::excluded,
};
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
        campaigns, checkpoints, claims, merkle_trees, ongoing_reward_assignments, pools, positions,
        rewards, specifications, tokens, transactions, tvl_measurements,
    },
    raw_specification::RawSpecification,
    Address, BigDecimal, BigUint, Bytes32, Campaign, Checkpoint, Claim, MerkleTree,
    OngoingRewardAssignment, Position, Reward, Specification, Token, Transaction, Tx,
    CAMPAIGNS_CHECKPOINT_ID,
};
use native_tls::{Certificate, TlsConnector};
use postgres_native_tls::MakeTlsConnector;
use thiserror::Error;

use crate::types::{DbConfig, IndexedCampaign};

const RECORDS_CHUNK_SIZE: usize = 200;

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

#[derive(Error, Debug)]
pub enum GetPoolTokenPricesInRange {
    #[error("Could not get database connection")]
    Connect(#[source] PoolError),
    #[error("Error while fetching pool token prices from the database")]
    Fetch(#[source] diesel::result::Error),
    #[error("No up to date pool token prices in the database")]
    NoData,
}

struct IndexingAccumulator {
    pub valid_campaigns: usize,
    pub invalid_campaigns: usize,
    pub campaigns: Vec<Campaign>,
    pub specifications: Vec<Specification>,
    pub rewards: Vec<Reward>,
}

pub struct UpdatedTransaction {
    pub old_hash: Bytes32,
    pub new_hash: Bytes32,
    pub new_body: Tx,
    pub broadcasted_at: NaiveDateTime,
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

#[derive(Clone)]
pub struct Db {
    connection_pool: deadpool::Pool<AsyncPgConnection>,
}

impl Debug for Db {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Metrom backend database")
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
        .max_size(5)
        .build()
        .map_err(ConnectError::BuildConnectionPool)?;
        let _ = pool.get().await.map_err(ConnectError::GetConnection)?;
        Ok(Self {
            connection_pool: pool,
        })
    }

    pub async fn save_whitelisted_reward_tokens(
        &self,
        tokens: Vec<Token>,
    ) -> Result<(), WriteDbError> {
        self.connection_pool
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .transaction(|tx_connection| {
                async move {
                    for tokens in tokens.chunks(RECORDS_CHUNK_SIZE) {
                        diesel::insert_into(tokens::table)
                            .values(tokens)
                            .on_conflict_do_nothing()
                            .execute(tx_connection)
                            .await?;
                    }

                    diesel::result::QueryResult::Ok(())
                }
                .scope_boxed()
            })
            .await
            .map_err(WriteDbError::Write)
    }

    pub async fn get_checkpoint(
        &self,
        chain_id: &BigUint,
    ) -> Result<Option<Checkpoint>, ReadDbError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(ReadDbError::Connect)?;
        checkpoints::table
            .filter(
                checkpoints::chain_id
                    .eq(chain_id)
                    .and(checkpoints::id.eq(CAMPAIGNS_CHECKPOINT_ID.clone())),
            )
            .select(Checkpoint::as_select())
            .first(&mut connection)
            .await
            .optional()
            .map_err(ReadDbError::Fetch)
    }

    pub async fn valid_pool_exists(
        &self,
        chain_id: &BigUint,
        pool_address: &Address,
    ) -> Result<bool, ReadDbError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(ReadDbError::Connect)?;

        diesel::select(exists(
            pools::table.filter(
                pools::chain_id
                    .eq(chain_id)
                    .and(pools::address.eq(pool_address)),
            ),
        ))
        .get_result(&mut connection)
        .await
        .map_err(ReadDbError::Fetch)
    }

    pub async fn advance_indexing(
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
                specifications: vec![],
                rewards: vec![],
            },
            |mut accumulator, indexed_campaign| {
                if indexed_campaign.campaign.valid {
                    accumulator.valid_campaigns += 1;
                } else {
                    accumulator.invalid_campaigns += 1;
                }

                accumulator.campaigns.push(indexed_campaign.campaign);
                accumulator
                    .rewards
                    .extend(indexed_campaign.rewards.into_iter());

                if let Some(specification) = indexed_campaign.specification {
                    accumulator.specifications.push(specification);
                }

                accumulator
            },
        );

        self.connection_pool
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .transaction(|tx_connection| {
                async move {
                    for campaigns in accumulator.campaigns.chunks(RECORDS_CHUNK_SIZE) {
                        diesel::insert_into(campaigns::table)
                            .values(campaigns)
                            .execute(tx_connection)
                            .await?;
                    }

                    for rewards in accumulator.rewards.chunks(RECORDS_CHUNK_SIZE) {
                        diesel::insert_into(rewards::table)
                            .values(rewards)
                            .on_conflict_do_nothing()
                            .execute(tx_connection)
                            .await?;
                    }

                    for specifications in accumulator.specifications.chunks(RECORDS_CHUNK_SIZE) {
                        diesel::insert_into(specifications::table)
                            .values(specifications)
                            .on_conflict_do_nothing()
                            .execute(tx_connection)
                            .await?;
                    }

                    diesel::insert_into(checkpoints::table)
                        .values((
                            checkpoints::chain_id.eq(chain_id),
                            checkpoints::id.eq(CAMPAIGNS_CHECKPOINT_ID.clone()),
                            checkpoints::block_number.eq(checkpoint_block),
                        ))
                        .on_conflict((checkpoints::chain_id, checkpoints::id))
                        .do_update()
                        .set(checkpoints::block_number.eq(excluded(checkpoints::block_number)))
                        .execute(tx_connection)
                        .await?;

                    diesel::result::QueryResult::Ok(())
                }
                .scope_boxed()
            })
            .await
            .map_err(WriteDbError::Write)?;

        Ok((accumulator.valid_campaigns, accumulator.invalid_campaigns))
    }

    pub async fn get_processable_campaigns(
        &self,
        chain_id: &BigUint,
        update_time: &NaiveDateTime,
    ) -> Result<Vec<(Campaign, String, Option<RawSpecification>)>, ReadDbError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(ReadDbError::Connect)?;

        campaigns::table
            .inner_join(
                pools::table.on(campaigns::chain_id
                    .eq(pools::chain_id)
                    .and(campaigns::pool_address.eq(pools::address))),
            )
            .left_join(
                specifications::table.on(specifications::chain_id
                    .eq(campaigns::chain_id)
                    .and(campaigns::id.eq(specifications::campaign_id))),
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
            .select((
                Campaign::as_select(),
                pools::amm,
                specifications::body.nullable(),
            ))
            .load(&mut connection)
            .await
            .map_err(ReadDbError::Fetch)
    }

    pub async fn get_campaign_rewards(
        &self,
        campaign: &Campaign,
    ) -> Result<Vec<Reward>, ReadDbError> {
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

    pub async fn get_campaign_positions(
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

    pub async fn save_processed_campaign(
        &self,
        campaign: &Campaign,
        updated_positions: &[Position],
        updated_ongoing_reward_assignments: &[OngoingRewardAssignment],
    ) -> Result<(), WriteDbError> {
        self.connection_pool
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .transaction(move |tx_connection| {
                async move {
                    for updated_ongoing_reward_assignments in
                        updated_ongoing_reward_assignments.chunks(RECORDS_CHUNK_SIZE)
                    {
                        diesel::insert_into(ongoing_reward_assignments::table)
                            .values(updated_ongoing_reward_assignments)
                            .on_conflict((
                                ongoing_reward_assignments::chain_id,
                                ongoing_reward_assignments::campaign_id,
                                ongoing_reward_assignments::account,
                                ongoing_reward_assignments::token_address,
                            ))
                            .do_update()
                            .set(
                                ongoing_reward_assignments::amount
                                    .eq(ongoing_reward_assignments::amount
                                        + excluded(ongoing_reward_assignments::amount)),
                            )
                            .execute(tx_connection)
                            .await?;
                    }

                    for updated_positions in updated_positions.chunks(RECORDS_CHUNK_SIZE) {
                        diesel::insert_into(positions::table)
                            .values(updated_positions)
                            .on_conflict((
                                positions::chain_id,
                                positions::campaign_id,
                                positions::id,
                            ))
                            .do_update()
                            .set(positions::liquidity.eq(excluded(positions::liquidity)))
                            .execute(tx_connection)
                            .await?;
                    }

                    diesel::update(campaigns::table)
                        .filter(
                            campaigns::chain_id
                                .eq(&campaign.chain_id)
                                .and(campaigns::id.eq(&campaign.id)),
                        )
                        .set((
                            campaigns::updated_at.eq(&campaign.updated_at),
                            campaigns::tick.eq(&campaign.tick),
                        ))
                        .execute(tx_connection)
                        .await?;

                    diesel::result::QueryResult::Ok(())
                }
                .scope_boxed()
            })
            .await
            .map_err(WriteDbError::Write)
    }

    pub async fn get_snapshottable_campaigns(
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
            .map_err(ReadDbError::Fetch)
    }

    pub async fn get_campaign_ongoing_reward_assignments(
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

    pub async fn update_snapshot(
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
                    for updated_claims in updated_claims.chunks(RECORDS_CHUNK_SIZE) {
                        diesel::insert_into(claims::table)
                            .values(updated_claims)
                            .on_conflict((
                                claims::chain_id,
                                claims::campaign_id,
                                claims::account,
                                claims::token_address,
                            ))
                            .do_update()
                            .set(claims::amount.eq(excluded(claims::amount)))
                            .execute(tx_connection)
                            .await?;
                    }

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
                            // assignments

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

    pub async fn get_transactions_sorted_by_nonce(
        &self,
        chain_id: &BigUint,
    ) -> Result<Vec<Transaction>, ReadDbError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(ReadDbError::Connect)?;

        transactions::table
            .filter(transactions::chain_id.eq(chain_id))
            .select(Transaction::as_select())
            .order_by(transactions::nonce.asc())
            .load(&mut connection)
            .await
            .map_err(ReadDbError::Fetch)
    }

    pub async fn update_transactions(
        &self,
        chain_id: &BigUint,
        deletable_transaction_hashes: Vec<Bytes32>,
        updated_transaction: Option<UpdatedTransaction>,
    ) -> Result<(), WriteDbError> {
        self.connection_pool
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .transaction(move |tx_connection| {
                async move {
                    diesel::delete(
                        transactions::table.filter(
                            transactions::chain_id
                                .eq(chain_id)
                                .and(transactions::hash.eq_any(deletable_transaction_hashes)),
                        ),
                    )
                    .execute(tx_connection)
                    .await?;

                    if let Some(updated_transaction) = updated_transaction {
                        diesel::update(transactions::table)
                            .filter(
                                transactions::chain_id
                                    .eq(chain_id)
                                    .and(transactions::hash.eq(updated_transaction.old_hash)),
                            )
                            .set((
                                transactions::hash.eq(updated_transaction.new_hash),
                                transactions::body.eq(updated_transaction.new_body),
                                transactions::broadcasted_at.eq(updated_transaction.broadcasted_at),
                            ))
                            .execute(tx_connection)
                            .await?;
                    }

                    diesel::result::QueryResult::Ok(())
                }
                .scope_boxed()
            })
            .await
            .map_err(WriteDbError::Write)
    }

    pub async fn get_max_transactions_nonce(
        &self,
        chain_id: &BigUint,
    ) -> Result<Option<i32>, ReadDbError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(ReadDbError::Connect)?;

        transactions::table
            .filter(transactions::chain_id.eq(chain_id))
            .select(max(transactions::nonce))
            .first::<Option<i32>>(&mut connection)
            .await
            .map_err(ReadDbError::Fetch)
    }

    pub async fn insert_transaction(
        &self,
        new_transaction: Transaction,
    ) -> Result<(), WriteDbError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(WriteDbError::Connect)?;

        diesel::insert_into(transactions::table)
            .values(new_transaction)
            .execute(&mut connection)
            .await
            .map_err(WriteDbError::Write)?;

        Ok(())
    }

    pub async fn get_pool_tvl_measurements_in_range(
        &self,
        chain_id: &BigUint,
        pool_address: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> Result<Vec<BigDecimal>, ReadDbError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(ReadDbError::Connect)?;
        tvl_measurements::table
            .filter(
                tvl_measurements::chain_id
                    .eq(chain_id)
                    .and(tvl_measurements::pool_address.eq(pool_address))
                    .and(tvl_measurements::block_timestamp.ge(from))
                    .and(tvl_measurements::block_timestamp.lt(to)),
            )
            .select(tvl_measurements::tvl)
            .load(&mut connection)
            .await
            .map_err(ReadDbError::Fetch)
    }
}

#[cfg(test)]
mockall::mock! {
    pub Db {
        pub async fn connect(db_config: &DbConfig) -> Result<Self, ConnectError>;

        pub async fn save_whitelisted_reward_tokens(
            &self,
            tokens: Vec<Token>
        ) -> Result<(), WriteDbError>;

        pub async fn get_checkpoint(
            &self,
            chain_id: &BigUint
        ) -> Result<Option<Checkpoint>, ReadDbError>;

        pub async fn valid_pool_exists(
            &self,
            chain_id: &BigUint,
            pool_address: &Address,
        ) -> Result<bool, ReadDbError>;

        pub async fn advance_indexing(
            &self,
            chain_id: &BigUint,
            checkpoint_block: &BigUint,
            indexed_campaigns: Vec<IndexedCampaign>,
        ) -> Result<(usize, usize), WriteDbError>;

        #[allow(clippy::type_complexity)]
        pub async fn get_processable_campaigns(
            &self,
            chain_id: &BigUint,
            update_time: &NaiveDateTime,
        ) -> Result<Vec<(Campaign, String, Option<RawSpecification>)>, ReadDbError>;

        pub async fn get_campaign_rewards(
            &self,
            campaign: &Campaign,
        ) -> Result<Vec<Reward>, ReadDbError>;

        pub async fn get_campaign_positions(
            &self,
            campaign: &Campaign,
        ) -> Result<Vec<Position>, ReadDbError>;

        pub async fn save_processed_campaign(
            &self,
            campaign: &Campaign,
            updated_positions: &[Position],
            updated_ongoing_reward_assignments: &[OngoingRewardAssignment],
        ) -> Result<(), WriteDbError>;

        pub async fn get_snapshottable_campaigns(
            &self,
            chain_id: &BigUint
        ) -> Result<Vec<Campaign>, ReadDbError>;

        pub async fn get_campaign_ongoing_reward_assignments(
            &self,
            campaign: &Campaign,
        ) -> Result<Vec<OngoingRewardAssignment>, ReadDbError>;

        pub async fn update_snapshot(
            &self,
            snapshot_time: NaiveDateTime,
            campaign: &Campaign,
            updated_claims: Vec<Claim>,
            merkle_tree: Option<MerkleTree>,
        ) -> Result<(), WriteDbError>;

        pub async fn get_transactions_sorted_by_nonce(
            &self,
            chain_id: &BigUint
        ) -> Result<Vec<Transaction>, ReadDbError>;

        pub async fn update_transactions(
            &self,
            chain_id: &BigUint,
            deletable_transaction_hashes: Vec<Bytes32>,
            updated_transaction: Option<UpdatedTransaction>,
        ) -> Result<(), WriteDbError>;

        pub async fn get_max_transactions_nonce(
            &self,
            chain_id: &BigUint
        ) -> Result<Option<i32>, ReadDbError>;

        pub async fn insert_transaction(
            &self,
            new_transaction: Transaction,
        ) -> Result<(), WriteDbError>;

        pub async fn get_pool_tvl_measurements_in_range(
            &self,
            chain_id: &BigUint,
            pool_address: Address,
            from: NaiveDateTime,
            to: NaiveDateTime,
        ) -> Result<Vec<BigDecimal>, ReadDbError>;
    }

    impl Clone for Db {
        fn clone(&self) -> Self;
    }

    impl Debug for Db {
        fn fmt<'a>(&self, f: &mut std::fmt::Formatter<'a>) -> std::fmt::Result;
    }
}
