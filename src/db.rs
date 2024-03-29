pub mod models;
pub mod schema;

use std::fmt::{Debug, Display, Formatter};

use bigdecimal::BigDecimal;
use derive_more::{Add, AddAssign, Deref, Display, Div, FromStr, Mul, MulAssign, Sub};
use diesel::{
    deserialize::{self, FromSql},
    pg::{Pg, PgValue},
    serialize::{self, ToSql},
    sql_types::{Bytea, Numeric},
    AsExpression, ConnectionError, FromSqlRow,
};
use diesel_async::{
    pg::AsyncPgConnection,
    pooled_connection::{
        deadpool::{BuildError, Pool},
        AsyncDieselConnectionManager,
    },
    AsyncConnection, RunQueryDsl,
};
use ethers::{
    types::{Address as EthersAddress, H256 as EthersH256},
    utils::hex::ToHexExt,
};
use num_bigint::ToBigInt;
use num_traits::Zero;
use serde::Serialize;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum ConnectError {
    #[error("Could not parse database connection string")]
    ParseUrl(#[from] url::ParseError),
    #[error("Could not connect to admin database")]
    AdminConnect(#[from] ConnectionError),
    #[error("Could not create application database")]
    CreateDatabase(#[source] diesel::result::Error),
    #[error("Could not grant privileges on application database")]
    GrantPrivileges(#[source] diesel::result::Error),
    #[error("Could not build connection pool")]
    BuildConnectionPool(#[from] BuildError),
}

#[tracing::instrument(skip_all)]
pub async fn connect(connection_string: &String) -> Result<Pool<AsyncPgConnection>, ConnectError> {
    let pool = Pool::builder(AsyncDieselConnectionManager::<AsyncPgConnection>::new(
        connection_string,
    ))
    .build()
    .map_err(ConnectError::BuildConnectionPool)?;

    if let Err(err) = pool.get().await {
        let parsed_url = connection_string
            .parse::<reqwest::Url>()
            .map_err(ConnectError::ParseUrl)?;

        let database = parsed_url.path().chars().skip(1).collect::<String>();
        let database = database.as_str();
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
            .map_err(|err| ConnectError::CreateDatabase(err))?;

        // grant privileges
        diesel::sql_query(format!(
            "GRANT ALL PRIVILEGES ON DATABASE \"{}\" TO \"{}\";",
            database, username
        ))
        .execute(&mut pg_db_connection)
        .await
        .map_err(|err| ConnectError::GrantPrivileges(err))?;
    }

    Ok(pool)
}

#[derive(
    Serialize,
    FromSqlRow,
    AsExpression,
    Deref,
    FromStr,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Clone,
    Copy,
)]
#[diesel(sql_type = Bytea)]
pub struct Address(pub EthersAddress);

impl Display for Address {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.encode_hex_with_prefix())
    }
}

impl FromSql<Bytea, Pg> for Address {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        let value = <Vec<u8> as FromSql<Bytea, Pg>>::from_sql(bytes)?;
        Ok(Address(EthersAddress::from_slice(value.as_slice())))
    }
}

impl ToSql<Bytea, Pg> for Address {
    fn to_sql<'b>(&'b self, out: &mut serialize::Output<'b, '_, Pg>) -> serialize::Result {
        let value = self.0.as_bytes();
        <&[u8] as ToSql<Bytea, Pg>>::to_sql(&value, &mut out.reborrow())
    }
}

#[derive(
    FromSqlRow,
    AsExpression,
    Deref,
    Display,
    FromStr,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Clone,
    Add,
    Sub,
    Mul,
    Div,
    AddAssign,
    MulAssign,
)]
#[mul(forward)]
#[div(forward)]
#[diesel(sql_type = Numeric)]
pub struct BigUint(pub num_bigint::BigUint);

impl BigUint {
    pub fn zero() -> Self {
        BigUint(num_bigint::BigUint::zero())
    }
}

impl serde::Serialize for BigUint {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.0.to_string())
    }
}

#[derive(Error, Debug)]
pub enum BigUintFromSqlError {
    #[error("Could not convert value to BigInt")]
    ConvertBigInt,
    #[error("Could not convert BigInt value to BigUnt")]
    ConvertBigUint,
}

impl FromSql<Numeric, Pg> for BigUint {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        let value = <BigDecimal as FromSql<Numeric, Pg>>::from_sql(bytes)?;
        let value = value
            .to_bigint()
            .ok_or(BigUintFromSqlError::ConvertBigInt)?
            .to_biguint()
            .ok_or(BigUintFromSqlError::ConvertBigUint)?;
        Ok(BigUint(value))
    }
}

impl ToSql<Numeric, Pg> for BigUint {
    fn to_sql<'b>(&'b self, out: &mut serialize::Output<'b, '_, Pg>) -> serialize::Result {
        let value = BigDecimal::new(
            self.0
                .to_bigint()
                .ok_or(BigUintFromSqlError::ConvertBigInt)?,
            0,
        );
        <BigDecimal as ToSql<Numeric, Pg>>::to_sql(&value, &mut out.reborrow())
    }
}

#[derive(
    FromSqlRow,
    AsExpression,
    Deref,
    Display,
    FromStr,
    Debug,
    PartialEq,
    Clone,
    Add,
    Sub,
    Mul,
    Div,
    AddAssign,
    MulAssign,
)]
#[diesel(sql_type = Numeric)]
pub struct BigInt(pub num_bigint::BigInt);

impl BigInt {
    #[inline]
    pub fn to_biguint(&self) -> Option<BigUint> {
        self.0.to_biguint().map(|bu| BigUint(bu))
    }
}

#[derive(Error, Debug)]
pub enum BigIntFromSqlError {
    #[error("Could not convert value to BigInt")]
    ConvertBigInt,
}

impl FromSql<Numeric, Pg> for BigInt {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        let value = <BigDecimal as FromSql<Numeric, Pg>>::from_sql(bytes)?;
        let value = value.to_bigint().ok_or(BigIntFromSqlError::ConvertBigInt)?;
        Ok(BigInt(value))
    }
}

impl ToSql<Numeric, Pg> for BigInt {
    fn to_sql<'b>(&'b self, out: &mut serialize::Output<'b, '_, Pg>) -> serialize::Result {
        let value = BigDecimal::new(self.0.clone(), 0);
        <BigDecimal as ToSql<Numeric, Pg>>::to_sql(&value, &mut out.reborrow())
    }
}

#[derive(FromSqlRow, AsExpression, Deref, FromStr, Debug, PartialEq, Clone)]
#[diesel(sql_type = Bytea)]
pub struct Bytes32(pub EthersH256);

impl Display for Bytes32 {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.encode_hex_with_prefix())
    }
}

impl FromSql<Bytea, Pg> for Bytes32 {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        let value = <Vec<u8> as FromSql<Bytea, Pg>>::from_sql(bytes)?;
        Ok(Bytes32(EthersH256::from_slice(value.as_slice())))
    }
}

impl ToSql<Bytea, Pg> for Bytes32 {
    fn to_sql<'b>(&'b self, out: &mut serialize::Output<'b, '_, Pg>) -> serialize::Result {
        let value = self.0.as_bytes();
        <&[u8] as ToSql<Bytea, Pg>>::to_sql(&value, &mut out.reborrow())
    }
}
