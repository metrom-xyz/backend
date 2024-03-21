pub mod models;
pub mod schema;

use std::ops::Deref;

use anyhow::Context;
use diesel::{
    deserialize::{self, FromSql},
    pg::{Pg, PgValue},
    serialize::{self, ToSql},
    sql_types::Bytea,
    AsExpression, FromSqlRow,
};
use diesel_async::{
    pg::AsyncPgConnection,
    pooled_connection::{deadpool::Pool, AsyncDieselConnectionManager},
    AsyncConnection, RunQueryDsl,
};
use ethers::types::{Address, H256, U256};

pub async fn connect(url: &String) -> anyhow::Result<Pool<AsyncPgConnection>> {
    let db_connection_manager = AsyncDieselConnectionManager::<AsyncPgConnection>::new(url);
    match Pool::builder(db_connection_manager)
        .build()
        .context("Could not build connection pool to the database")
    {
        Ok(db_connection_pool) => Ok(db_connection_pool),
        Err(error) => {
            let parsed_url = reqwest::Url::parse(url).context(format!(
                "Could not parse database connection string {}",
                url
            ))?;

            let database = parsed_url.path().chars().skip(1).collect::<String>();
            let database = database.as_str();
            let username = parsed_url.username();
            tracing::error!(
                "Error connecting to database {}, trying to create it: {:?}",
                database,
                error
            );

            // connect to "postgres" database
            let mut pg_db_parsed_url = parsed_url.clone();
            pg_db_parsed_url.set_path("postgres");
            let mut pg_db_connection = AsyncPgConnection::establish(pg_db_parsed_url.as_str())
                .await
                .context("Could not connect to admin postgres database")?;

            // create database
            diesel::sql_query(format!("CREATE DATABASE \"{}\";", database))
                .execute(&mut pg_db_connection)
                .await
                .context(format!("Failed to create database {}", database))?;
            diesel::sql_query(format!(
                "GRANT ALL PRIVILEGES ON DATABASE \"{}\" TO \"{}\";",
                database, username
            ))
            .execute(&mut pg_db_connection)
            .await
            .context(format!(
                "Failed to grant privileges on database {} to user {}",
                database, username
            ))?;

            // the database has been created at this point: use the og url to connect
            let db_connection_manager = AsyncDieselConnectionManager::<AsyncPgConnection>::new(url);
            Pool::builder(db_connection_manager)
                .build()
                .context("Could not build connection pool to the database")
        }
    }
}

#[derive(FromSqlRow, AsExpression, Debug, PartialEq, Clone, Copy)]
#[diesel(sql_type = Bytea)]
pub struct DbAddress(pub Address);

impl Deref for DbAddress {
    type Target = Address;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl FromSql<Bytea, Pg> for DbAddress {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        let value = <Vec<u8> as FromSql<Bytea, Pg>>::from_sql(bytes)?;
        Ok(DbAddress(Address::from_slice(value.as_slice())))
    }
}

impl ToSql<Bytea, Pg> for DbAddress {
    fn to_sql<'b>(&'b self, out: &mut serialize::Output<'b, '_, Pg>) -> serialize::Result {
        let value = self.0.as_bytes();
        <&[u8] as ToSql<Bytea, Pg>>::to_sql(&value, &mut out.reborrow())
    }
}

#[derive(FromSqlRow, AsExpression, Debug, PartialEq, Clone, Copy)]
#[diesel(sql_type = Bytea)]
pub struct DbTxHash(pub H256);

impl Deref for DbTxHash {
    type Target = H256;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl FromSql<Bytea, Pg> for DbTxHash {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        let value = <Vec<u8> as FromSql<Bytea, Pg>>::from_sql(bytes)?;
        Ok(DbTxHash(H256::from_slice(value.as_slice())))
    }
}

impl ToSql<Bytea, Pg> for DbTxHash {
    fn to_sql<'b>(&'b self, out: &mut serialize::Output<'b, '_, Pg>) -> serialize::Result {
        let value = self.0.as_bytes();
        <&[u8] as ToSql<Bytea, Pg>>::to_sql(&value, &mut out.reborrow())
    }
}
