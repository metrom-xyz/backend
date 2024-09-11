use std::{fs, io};

use diesel::{
    dsl::{now, IntervalDsl},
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
    db_schema::{checkpoints, pools, token_price_measurements, tokens, tvl_measurements},
    BigUint, Checkpoint, Pool, Token, TokenPriceMeasurement, TvlMeasurement,
    KPI_TRACKER_CHECKPOINT_ID,
};
use native_tls::{Certificate, TlsConnector};
use postgres_native_tls::MakeTlsConnector;
use thiserror::Error;

use crate::commons::DbConfig;

const RECORDS_CHUNK_SIZE: usize = 500;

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

    pub async fn update_tokens_and_pools(
        &self,
        tokens: Vec<Token>,
        pools: Vec<Pool>,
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

                    for pools in pools.chunks(RECORDS_CHUNK_SIZE) {
                        diesel::insert_into(pools::table)
                            .values(pools)
                            .on_conflict((pools::chain_id, pools::address))
                            .do_update()
                            .set(pools::fee.eq(excluded(pools::fee)))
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
                    .and(checkpoints::id.eq(KPI_TRACKER_CHECKPOINT_ID.clone())),
            )
            .select(Checkpoint::as_select())
            .first(&mut connection)
            .await
            .optional()
            .map_err(ReadDbError::Fetch)
    }

    pub async fn advance_token_prices_and_tvl_measurements(
        &self,
        chain_id: &BigUint,
        max_measurements_range_seconds: i32,
        token_price_measurements: Vec<TokenPriceMeasurement>,
        tvl_measurements: Vec<TvlMeasurement>,
    ) -> Result<(), WriteDbError> {
        self.connection_pool
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .transaction(|tx_connection| {
                async move {
                    diesel::delete(tvl_measurements::table)
                        .filter(
                            tvl_measurements::chain_id.eq(chain_id).and(
                                tvl_measurements::block_timestamp
                                    .lt(now - max_measurements_range_seconds.seconds()),
                            ),
                        )
                        .execute(tx_connection)
                        .await?;

                    diesel::delete(token_price_measurements::table)
                        .filter(
                            token_price_measurements::chain_id.eq(chain_id).and(
                                token_price_measurements::block_timestamp
                                    .lt(now - max_measurements_range_seconds.seconds()),
                            ),
                        )
                        .execute(tx_connection)
                        .await?;

                    for tvl_measurements in tvl_measurements.chunks(RECORDS_CHUNK_SIZE) {
                        diesel::insert_into(tvl_measurements::table)
                            .values(tvl_measurements)
                            .execute(tx_connection)
                            .await?;
                    }

                    for token_price_measurement in
                        token_price_measurements.chunks(RECORDS_CHUNK_SIZE)
                    {
                        diesel::insert_into(token_price_measurements::table)
                            .values(token_price_measurement)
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

    pub async fn advance_checkpointing(
        &self,
        chain_id: &BigUint,
        checkpoint_block: &BigUint,
    ) -> Result<(), WriteDbError> {
        self.connection_pool
            .get()
            .await
            .map_err(WriteDbError::Connect)?
            .transaction(|tx_connection| {
                async move {
                    diesel::insert_into(checkpoints::table)
                        .values((
                            checkpoints::chain_id.eq(chain_id),
                            checkpoints::id.eq(KPI_TRACKER_CHECKPOINT_ID.clone()),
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
            .map_err(WriteDbError::Write)
    }
}
