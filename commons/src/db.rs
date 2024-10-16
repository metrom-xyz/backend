use std::{fs, io};

use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod};
use native_tls::{Certificate, TlsConnector};
use postgres_native_tls::MakeTlsConnector;
use thiserror::Error;
use tokio_postgres::NoTls;

#[derive(Error, Debug)]
pub enum DbConnectError {
    #[error("Could not parse the provided connection string")]
    ParseConnectionString(#[source] tokio_postgres::Error),
    #[error("Could not read certificate file at the provided path")]
    ReadCertificateFile(#[source] io::Error),
    #[error("Could not load certificate")]
    LoadCertificate(#[source] native_tls::Error),
    #[error("Could not build TLS connector")]
    BuildTlsConnector(#[source] native_tls::Error),
    #[error("Could not build connection pool")]
    BuildConnectionPool(#[source] deadpool_postgres::BuildError),
    #[error("Could not get connection from pool")]
    GetConnection(#[source] deadpool_postgres::PoolError),
}

pub async fn connect(
    connection_string: String,
    ca_certificate_path: Option<String>,
    pool_size: usize,
) -> Result<Pool, DbConnectError> {
    let pg_config: tokio_postgres::Config = connection_string
        .parse()
        .map_err(DbConnectError::ParseConnectionString)?;
    let pool_manager_config = ManagerConfig {
        recycling_method: RecyclingMethod::Fast,
    };

    let pool_manager = if let Some(ca_certificate_path) = ca_certificate_path {
        let cert = fs::read(ca_certificate_path).map_err(DbConnectError::ReadCertificateFile)?;
        let cert = Certificate::from_pem(&cert).map_err(DbConnectError::LoadCertificate)?;
        let connector = TlsConnector::builder()
            .add_root_certificate(cert)
            .build()
            .map_err(DbConnectError::BuildTlsConnector)?;

        Manager::from_config(
            pg_config,
            MakeTlsConnector::new(connector),
            pool_manager_config,
        )
    } else {
        Manager::from_config(pg_config, NoTls, pool_manager_config)
    };

    let pool = deadpool_postgres::Pool::builder(pool_manager)
        .max_size(pool_size)
        .build()
        .map_err(DbConnectError::BuildConnectionPool)?;

    let _ = pool.get().await.map_err(DbConnectError::GetConnection)?;

    Ok(pool)
}
