use std::fmt::Display;

use alloy::{
    hex::ToHexExt,
    primitives::{Address, B256},
};
use postgres_types::{FromSql, ToSql};
use serde::Deserialize;
use thiserror::Error;

#[derive(Debug, Deserialize, Copy, Clone, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "type", content = "value")]
pub enum AmmPoolId {
    Address(Address),
    B256(B256),
}

impl AmmPoolId {
    pub fn encode_hex_with_prefix(&self) -> String {
        match self {
            Self::Address(value) => value.encode_hex_with_prefix(),
            Self::B256(value) => value.encode_hex_with_prefix(),
        }
    }
}

impl Display for AmmPoolId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Address(value) => write!(f, "{value}"),
            Self::B256(value) => write!(f, "{value}"),
        }
    }
}

#[derive(Error, Debug)]
pub enum PoolIdFromSql {
    #[error("Invalid bytes length {0} for pool id, expected 20 or 32")]
    InvalidBytesLength(usize),
}

impl<'a> FromSql<'a> for AmmPoolId {
    fn from_sql(
        ty: &tokio_postgres::types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        let bytes = <Vec<u8> as FromSql>::from_sql(ty, raw)?;
        match bytes.len() {
            20 => Ok(Self::Address(Address(bytes[..20].try_into().unwrap()))),
            32 => Ok(Self::B256(bytes[..32].try_into().unwrap())),
            length => Err(PoolIdFromSql::InvalidBytesLength(length).into()),
        }
    }

    tokio_postgres::types::accepts!(BYTEA);
}

impl ToSql for AmmPoolId {
    fn to_sql(
        &self,
        ty: &tokio_postgres::types::Type,
        out: &mut alloy::primitives::bytes::BytesMut,
    ) -> Result<tokio_postgres::types::IsNull, Box<dyn std::error::Error + Sync + Send>>
    where
        Self: Sized,
    {
        match self {
            Self::Address(value) => value.to_sql(ty, out),
            Self::B256(value) => value.to_sql(ty, out),
        }
    }

    tokio_postgres::types::accepts!(BYTEA);

    tokio_postgres::types::to_sql_checked!();
}
