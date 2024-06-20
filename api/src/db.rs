use std::{collections::HashMap, fs, io};

use async_trait::async_trait;
use diesel::{dsl::count, prelude::*};
use diesel_async::{
    pooled_connection::{
        deadpool::{BuildError, Pool as DeadpoolPool, PoolError},
        AsyncDieselConnectionManager, ManagerConfig,
    },
    AsyncPgConnection, RunQueryDsl,
};
use futures::FutureExt;
use metrom_commons::types::{
    db_schema::{blacklists, campaigns, claims, merkle_trees, whitelists},
    Address, BigUint, Blacklist, Bytes32, Claim, MerkleTree, Whitelist,
};
use native_tls::{Certificate, TlsConnector};
use postgres_native_tls::MakeTlsConnector;
use thiserror::Error;

use crate::{subgraph::OrderDirection, types::DbConfig};

#[derive(Error, Debug)]
pub enum ReadDbError {
    #[error("Could not get database connection")]
    Connect(#[source] PoolError),
    #[error("Could not fetch entities from the database")]
    Fetch(#[source] diesel::result::Error),
}

#[derive(Error, Debug)]
pub enum GetClaimsDataInChainByAddressError {
    #[error("Could not read database data")]
    Read(#[source] ReadDbError),
    #[error("Could not find Merkle tree for campaign with id {0}")]
    NoMerkleTree(Bytes32),
}

#[async_trait]
pub trait MetromDb: Clone + Send + 'static {
    async fn get_paginated_sorted_campaigns_data(
        &self,
        offset: i64,
        limit: i64,
        order_by: OrderDirection,
    ) -> Result<
        (
            BigUint,
            HashMap<Bytes32, (Option<Whitelist>, Option<Blacklist>)>,
        ),
        ReadDbError,
    >;

    async fn get_claims_data(
        &self,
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
    connection_pool: DeadpoolPool<AsyncPgConnection>,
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

        let pool = DeadpoolPool::builder(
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
    async fn get_paginated_sorted_campaigns_data(
        &self,
        offset: i64,
        limit: i64,
        order_by: OrderDirection,
    ) -> Result<
        (
            BigUint,
            HashMap<Bytes32, (Option<Whitelist>, Option<Blacklist>)>,
        ),
        ReadDbError,
    > {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(ReadDbError::Connect)?;

        let count: BigUint = campaigns::table
            .filter(campaigns::valid.eq(true))
            .select(count(campaigns::id))
            .first::<i64>(&mut connection)
            .await
            .map_err(ReadDbError::Fetch)?
            .into();

        let mut query = campaigns::table
            .left_join(whitelists::table.on(campaigns::id.eq(whitelists::campaign_id)))
            .left_join(blacklists::table.on(campaigns::id.eq(blacklists::campaign_id)))
            .filter(campaigns::valid.eq(true))
            .offset(offset)
            .limit(limit)
            .into_boxed();

        query = if order_by == OrderDirection::Asc {
            query.order_by(campaigns::created_at.asc())
        } else {
            query.order_by(campaigns::created_at.desc())
        };

        let data = query
            .select((
                campaigns::id,
                Option::<Whitelist>::as_select(),
                Option::<Blacklist>::as_select(),
            ))
            .load(&mut connection)
            .await
            .map_err(ReadDbError::Fetch)?
            .into_iter()
            .fold(
                HashMap::new(),
                |mut accumulator, (id, whitelist, blacklist)| {
                    accumulator.insert(id, (whitelist, blacklist));
                    accumulator
                },
            );

        Ok((count, data))
    }

    async fn get_claims_data(
        &self,
        address: &Address,
    ) -> Result<Vec<(MerkleTree, Vec<Claim>)>, GetClaimsDataInChainByAddressError> {
        let mut connection = self
            .connection_pool
            .get()
            .await
            .map_err(ReadDbError::Connect)
            .map_err(GetClaimsDataInChainByAddressError::Read)?;

        let user_claims: Vec<Claim> = claims::table
            .filter(claims::account.eq(address))
            .select(Claim::as_select())
            .load(&mut connection)
            .await
            .map_err(ReadDbError::Fetch)
            .map_err(GetClaimsDataInChainByAddressError::Read)?;

        let claims_by_campaign_id = user_claims.into_iter().fold(
            HashMap::<Bytes32, Vec<Claim>>::new(),
            |mut map, user_claim| {
                let entry = map.entry(user_claim.campaign_id.clone()).or_default();
                entry.push(user_claim);
                map
            },
        );

        let merkle_trees: Vec<MerkleTree> = merkle_trees::table
            .filter(merkle_trees::campaign_id.eq_any(claims_by_campaign_id.keys()))
            .select(MerkleTree::as_select())
            .load(&mut connection)
            .await
            .map_err(ReadDbError::Fetch)
            .map_err(GetClaimsDataInChainByAddressError::Read)?;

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
