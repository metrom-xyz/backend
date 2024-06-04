use std::{collections::HashMap, fs, io};

use async_trait::async_trait;
use diesel::prelude::*;
use diesel_async::{
    pooled_connection::{
        deadpool::{BuildError, Pool, PoolError},
        AsyncDieselConnectionManager, ManagerConfig,
    },
    AsyncPgConnection, RunQueryDsl,
};
use futures::FutureExt;
use metrom_commons::types::{
    db_schema::{claims, merkle_trees},
    Address, BigUint, Bytes32, Claim, MerkleTree,
};
use native_tls::{Certificate, TlsConnector};
use postgres_native_tls::MakeTlsConnector;
use thiserror::Error;

use crate::types::DbConfig;

#[derive(Error, Debug)]
pub enum GetClaimsDataInChainByAddressError {
    #[error("Could not get database connection")]
    Connect(#[source] PoolError),
    #[error("Could not fetch entities from the database")]
    Fetch(#[source] diesel::result::Error),
    #[error("Could not find Merkle tree for campaign with id {0}")]
    NoMerkleTree(Bytes32),
}

#[async_trait]
pub trait MetromDb: Clone + Send + 'static {
    async fn get_claims_data_in_chain_by_address(
        &self,
        chain_id: &BigUint,
        address: &Address,
    ) -> Result<Vec<(MerkleTree, Vec<Claim>)>, GetClaimsDataInChainByAddressError>;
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
impl MetromDb for Db {
    async fn get_claims_data_in_chain_by_address(
        &self,
        chain_id: &BigUint,
        address: &Address,
    ) -> Result<Vec<(MerkleTree, Vec<Claim>)>, GetClaimsDataInChainByAddressError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(GetClaimsDataInChainByAddressError::Connect)?;

        let user_claims: Vec<Claim> = claims::table
            .filter(
                claims::chain_id
                    .eq(chain_id)
                    .and(claims::account.eq(address)),
            )
            .select(Claim::as_select())
            .load(&mut connection)
            .await
            .map_err(GetClaimsDataInChainByAddressError::Fetch)?;

        let claims_by_campaign_id = user_claims.into_iter().fold(
            HashMap::<Bytes32, Vec<Claim>>::new(),
            |mut map, user_claim| {
                let entry = map.entry(user_claim.campaign_id.clone()).or_default();
                entry.push(user_claim);
                map
            },
        );

        let merkle_trees: Vec<MerkleTree> = merkle_trees::table
            .filter(
                merkle_trees::chain_id
                    .eq(chain_id)
                    .and(merkle_trees::campaign_id.eq_any(claims_by_campaign_id.keys())),
            )
            .select(MerkleTree::as_select())
            .load(&mut connection)
            .await
            .map_err(GetClaimsDataInChainByAddressError::Fetch)?;

        let mut merkle_trees_by_campaign_id = merkle_trees.into_iter().fold(
            HashMap::<Bytes32, MerkleTree>::new(),
            |mut map, merkle_tree| {
                map.insert(merkle_tree.campaign_id.clone(), merkle_tree);
                map
            },
        );

        let mut out = vec![];
        for (campaign_id, claims) in claims_by_campaign_id.into_iter() {
            let merkle_tree = merkle_trees_by_campaign_id.remove(&campaign_id);
            if let Some(merkle_tree) = merkle_tree {
                out.push((merkle_tree, claims));
            } else {
                return Err(GetClaimsDataInChainByAddressError::NoMerkleTree(
                    campaign_id,
                ));
            }
        }

        Ok(out)
    }
}
