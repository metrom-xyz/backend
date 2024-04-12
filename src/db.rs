use async_trait::async_trait;
use chrono::NaiveDateTime;
use diesel::prelude::*;
use diesel_async::{
    pooled_connection::{
        deadpool::{BuildError, Pool, PoolError},
        AsyncDieselConnectionManager,
    },
    scoped_futures::ScopedFutureExt,
    AsyncConnection, AsyncPgConnection, RunQueryDsl,
};
use thiserror::Error;

use crate::types::{
    db_schema::{campaigns, checkpoints, positions, rewards},
    BigInt, BigUint, Campaign, Checkpoint, Position, Reward,
};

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
        new_campaigns: &Vec<Campaign>,
        new_rewards: &Vec<Reward>,
    ) -> Result<(), WriteDbError>;

    async fn get_updatable_campaigns(
        &self,
        chain_id: &BigUint,
        block_number: &BigUint,
        block_timestamp: &NaiveDateTime,
    ) -> Result<Vec<Campaign>, ReadDbError>;

    async fn activate_campaign(
        &self,
        campaign: &Campaign,
        block: &BigUint,
        positions: &Vec<Position>,
        pool_tick: &BigInt,
        resolved_amm: &String,
    ) -> Result<(), WriteDbError>;

    async fn get_campaign_positions(
        &self,
        campaign: &Campaign,
    ) -> Result<Vec<Position>, ReadDbError>;

    async fn update_campaign(
        &self,
        campaign: &Campaign,
        block: &BigUint,
        positions: &Vec<Position>,
    ) -> Result<(), WriteDbError>;

    async fn get_snapshottable_campaigns(
        &self,
        chain_id: &BigUint,
    ) -> Result<Vec<Campaign>, ReadDbError>;

    async fn get_campaign_rewards(&self, campaign: &Campaign) -> Result<Vec<Reward>, ReadDbError>;

    async fn get_campaign_non_zero_weight_positions(
        &self,
        campaign: &Campaign,
    ) -> Result<Vec<Position>, ReadDbError>;
}

#[derive(Error, Debug)]
pub enum ConnectError {
    #[error("Could not parse database connection string")]
    ParseUrl(#[source] url::ParseError),
    #[error("Could not connect to admin database")]
    AdminConnect(#[source] ConnectionError),
    #[error("Could not create application database")]
    CreateDatabase(#[source] diesel::result::Error),
    #[error("Could not grant privileges on application database")]
    GrantPrivileges(#[source] diesel::result::Error),
    #[error("Could not build connection pool")]
    BuildConnectionPool(#[source] BuildError),
}

pub struct Db {
    connection_pool: Pool<AsyncPgConnection>,
}

impl Clone for Db {
    fn clone(&self) -> Self {
        Self {
            connection_pool: self.connection_pool.clone(),
        }
    }
}

impl Db {
    pub async fn connect(url: &String) -> Result<Self, ConnectError> {
        let pool = Pool::builder(AsyncDieselConnectionManager::<AsyncPgConnection>::new(url))
            .build()
            .map_err(ConnectError::BuildConnectionPool)?;

        if let Err(err) = pool.get().await {
            let parsed_url = url
                .parse::<reqwest::Url>()
                .map_err(ConnectError::ParseUrl)?;

            let database = &parsed_url.path().chars().skip(1).collect::<String>();
            let username = parsed_url.username();
            tracing::debug!(
                database,
                error = ?err,
                "Error connecting to database, trying to create it",
            );

            // connect to "postgres" database
            let mut pg_db_parsed_url = parsed_url.clone();
            pg_db_parsed_url.set_path("postgres");
            let mut pg_db_connection = AsyncPgConnection::establish(pg_db_parsed_url.as_str())
                .await
                .map_err(ConnectError::AdminConnect)?;

            // create database
            diesel::sql_query(format!("CREATE DATABASE \"{}\";", database))
                .execute(&mut pg_db_connection)
                .await
                .map_err(ConnectError::CreateDatabase)?;

            // grant privileges
            diesel::sql_query(format!(
                "GRANT ALL PRIVILEGES ON DATABASE \"{}\" TO \"{}\";",
                database, username
            ))
            .execute(&mut pg_db_connection)
            .await
            .map_err(ConnectError::GrantPrivileges)?;
        }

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
        new_campaigns: &Vec<Campaign>,
        new_rewards: &Vec<Reward>,
    ) -> Result<(), WriteDbError> {
        self.connection_pool
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .transaction(|tx_connection| {
                async move {
                    if !new_campaigns.is_empty() {
                        tracing::info!(
                            amount = new_campaigns.len(),
                            "Inserting new campaigns into the database"
                        );
                        diesel::insert_into(campaigns::table)
                            .values(new_campaigns)
                            .on_conflict_do_nothing()
                            .execute(tx_connection)
                            .await?;
                        diesel::insert_into(rewards::table)
                            .values(new_rewards)
                            .on_conflict_do_nothing()
                            .execute(tx_connection)
                            .await?;
                    }

                    tracing::debug!(block = %checkpoint_block, "Updating chain checkpoint block");
                    diesel::insert_into(checkpoints::table)
                        .values((
                            checkpoints::chain_id.eq(chain_id),
                            checkpoints::block_number.eq(checkpoint_block),
                        ))
                        .on_conflict(checkpoints::chain_id)
                        .do_update()
                        .set(checkpoints::block_number.eq(checkpoint_block))
                        .execute(tx_connection)
                        .await?;

                    diesel::result::QueryResult::Ok(())
                }
                .scope_boxed()
            })
            .await
            .map_err(WriteDbError::Write)
    }

    async fn get_updatable_campaigns(
        &self,
        chain_id: &BigUint,
        block_number: &BigUint,
        block_timestamp: &NaiveDateTime,
    ) -> Result<Vec<Campaign>, ReadDbError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(ReadDbError::Connect)?;

        Ok(campaigns::table
            .filter(
                campaigns::chain_id.eq(chain_id).and(
                    campaigns::from.lt(block_timestamp).and(
                        campaigns::update_block
                            .is_null()
                            .or(campaigns::update_block.lt(block_number)),
                    ),
                ),
            )
            .select(Campaign::as_select())
            .load(&mut connection)
            .await
            .map_err(ReadDbError::Fetch)?)
    }

    async fn activate_campaign(
        &self,
        campaign: &Campaign,
        block: &BigUint,
        positions: &Vec<Position>,
        pool_tick: &BigInt,
        resolved_amm: &String,
    ) -> Result<(), WriteDbError> {
        self.connection_pool
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .transaction(|tx_connection| {
                async move {
                    tracing::info!(
                        amount = positions.len(),
                        "Inserting new positions into database"
                    );
                    diesel::insert_into(positions::table)
                        .values(positions)
                        .execute(tx_connection)
                        .await?;

                    tracing::debug!(
                        from_block = %block,
                        pool_tick = %pool_tick,
                        "Updating campaign's update block and pool tick",
                    );
                    diesel::update(campaigns::table)
                        .filter(
                            campaigns::chain_id
                                .eq(&campaign.chain_id)
                                .and(campaigns::address.eq(&campaign.address)),
                        )
                        .set((
                            campaigns::update_block.eq(Some(block)),
                            campaigns::pool_tick.eq(Some(pool_tick)),
                            campaigns::amm.eq(Some(resolved_amm)),
                        ))
                        .execute(tx_connection)
                        .await?;

                    diesel::result::QueryResult::Ok(())
                }
                .scope_boxed()
            })
            .await
            .map_err(|err| WriteDbError::Write(err))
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
                    .and(positions::campaign_address.eq(&campaign.address)),
            )
            .select(Position::as_select())
            .load(&mut connection)
            .await
            .map_err(ReadDbError::Fetch)
    }

    async fn update_campaign(
        &self,
        campaign: &Campaign,
        block: &BigUint,
        positions: &Vec<Position>,
    ) -> Result<(), WriteDbError> {
        self.connection_pool
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .transaction(move |tx_connection| {
                async move {
                    tracing::debug!("Updating positions in the database");
                    for position in positions.iter() {
                        diesel::insert_into(positions::table)
                            .values(position)
                            .on_conflict((
                                positions::chain_id,
                                positions::campaign_address,
                                positions::subgraph_id,
                            ))
                            .do_update()
                            .set(position)
                            .execute(tx_connection)
                            .await?;
                    }

                    tracing::debug!("Updating campaign in the database");
                    diesel::update(campaigns::table)
                        .filter(
                            campaigns::chain_id
                                .eq(&campaign.chain_id)
                                .and(campaigns::address.eq(&campaign.address)),
                        )
                        .set((
                            campaigns::pool_tick.eq(&campaign.pool_tick),
                            campaigns::update_block.eq(Some(block)),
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
            .inner_join(
                positions::table.on(campaigns::chain_id
                    .eq(positions::chain_id)
                    .and(campaigns::address.eq(positions::campaign_address))),
            )
            .filter(
                campaigns::chain_id
                    .eq(chain_id)
                    .and(campaigns::update_block.is_not_null())
                    .and(positions::weight.gt(&BigUint::zero())),
            )
            .select(Campaign::as_select())
            .load(&mut connection)
            .await
            .map_err(|err| ReadDbError::Fetch(err))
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
                    .and(rewards::campaign_address.eq(&campaign.address)),
            )
            .select(Reward::as_select())
            .load(&mut connection)
            .await
            .map_err(ReadDbError::Fetch)
    }

    async fn get_campaign_non_zero_weight_positions(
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
                    .and(positions::campaign_address.eq(&campaign.address))
                    .and(positions::weight.gt(BigUint::zero())),
            )
            .select(Position::as_select())
            .load(&mut connection)
            .await
            .map_err(ReadDbError::Fetch)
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
            new_campaigns: &Vec<Campaign>,
            new_rewards: &Vec<Reward>,
        ) -> Result<(), WriteDbError>;

        async fn get_updatable_campaigns(
            &self,
            chain_id: &BigUint,
            block_number: &BigUint,
            block_timestamp: &NaiveDateTime,
        ) -> Result<Vec<Campaign>, ReadDbError>;

        async fn activate_campaign(
            &self,
            campaign: &Campaign,
            block: &BigUint,
            positions: &Vec<Position>,
            pool_tick: &BigInt,
            resolved_amm: &String,
        ) -> Result<(), WriteDbError>;

        async fn get_campaign_positions(&self, campaign: &Campaign)
            -> Result<Vec<Position>, ReadDbError>;

        async fn update_campaign(
            &self,
            campaign: &Campaign,
            block: &BigUint,
            positions: &Vec<Position>,
        ) -> Result<(), WriteDbError>;

        async fn get_snapshottable_campaigns(
            &self,
            chain_id: &BigUint,
        ) -> Result<Vec<Campaign>, ReadDbError>;

        async fn get_campaign_rewards(
            &self,
            campaign: &Campaign
        ) -> Result<Vec<Reward>, ReadDbError>;

        async fn get_campaign_non_zero_weight_positions(
            &self,
            campaign: &Campaign,
        ) -> Result<Vec<Position>, ReadDbError>;
    }

    impl Clone for Db {
        fn clone(&self) -> Self;
    }
}
