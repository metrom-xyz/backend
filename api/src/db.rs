use std::{fs, io};

use async_trait::async_trait;
use diesel::prelude::*;
use diesel_async::{
    pooled_connection::{
        deadpool::{BuildError, Pool, PoolError},
        AsyncDieselConnectionManager, ManagerConfig,
    },
    AsyncPgConnection,
};
use futures::FutureExt;
use native_tls::{Certificate, TlsConnector};
use postgres_native_tls::MakeTlsConnector;
use thiserror::Error;

use crate::types::DbConfig;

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
pub trait MetromDb: Clone + Send + 'static {}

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

        let pool = Pool::builder(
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
impl MetromDb for Db {}
