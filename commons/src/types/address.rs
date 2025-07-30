use std::{fmt::Display, str::FromStr};

use alloy::{
    hex::{FromHex, ToHexExt},
    primitives::{Address as B160Address, B256, Bytes, wrap_fixed_bytes},
};
use postgres_types::{FromSql, ToSql};
use serde::{Deserialize, Serialize};
use thiserror::Error;

wrap_fixed_bytes!(pub struct B256Address<32>;);

// this is a generalized version of an on-chain "address" representation,
// to accomodate for non-EVM chains

#[derive(Debug, Serialize, Deserialize, Copy, Clone, Eq, PartialEq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "kebab-case")]
#[serde(untagged)]
pub enum Address {
    #[cfg_attr(feature = "utoipa", schema(value_type = String, example = "0x0000000000000000000000000000000000000001"))]
    /// EVM-style 160 bits address
    B160(B160Address),
    #[cfg_attr(feature = "utoipa", schema(value_type = String, example = "0x0000000000000000000000000000000000000000000000000000000000000001"))]
    /// Generic 256 bits address (compatible with the Aptos format, for example)
    B256(B256Address),
}

impl Address {
    pub const ZERO: Self = Self::B160(B160Address::ZERO);

    pub fn is_zero(&self) -> bool {
        match self {
            Self::B160(value) => value.is_zero(),
            Self::B256(value) => value.is_zero(),
        }
    }

    pub fn random() -> Self {
        Self::B160(B160Address::random())
    }

    pub fn as_b160(&self) -> anyhow::Result<B160Address> {
        match self {
            Self::B160(address) => Ok(*address),
            _ => anyhow::bail!("Not a B160 address"),
        }
    }

    pub fn as_b256(&self) -> anyhow::Result<B256Address> {
        match self {
            Self::B256(address) => Ok(*address),
            _ => anyhow::bail!("Not a B256 address"),
        }
    }

    pub fn as_slice(&self) -> &[u8] {
        match self {
            Self::B160(address) => address.as_slice(),
            Self::B256(address) => address.as_slice(),
        }
    }
}

macro_rules! impl_to_hex_ext_item {
    ($name:ident) => {
        fn $name(&self) -> String {
            match self {
                Self::B160(value) => value.$name(),
                Self::B256(value) => value.$name(),
            }
        }
    };
}

impl ToHexExt for Address {
    impl_to_hex_ext_item!(encode_hex);
    impl_to_hex_ext_item!(encode_hex_with_prefix);
    impl_to_hex_ext_item!(encode_hex_upper);
    impl_to_hex_ext_item!(encode_hex_upper_with_prefix);
}

impl From<B160Address> for Address {
    fn from(value: B160Address) -> Self {
        Self::B160(value)
    }
}

impl From<B256> for Address {
    fn from(value: B256) -> Self {
        Self::B256(B256Address(value))
    }
}

impl From<Address> for Bytes {
    fn from(value: Address) -> Self {
        match value {
            Address::B160(value) => value.0.into(),
            Address::B256(value) => value.0.into(),
        }
    }
}

#[derive(Error, Debug)]
pub enum AddressFromHexError {
    #[error("Invalid hex provided: cannot convert to address")]
    Invalid,
}

impl FromHex for Address {
    type Error = AddressFromHexError;

    fn from_hex<T: AsRef<[u8]>>(hex: T) -> Result<Self, Self::Error> {
        if let Ok(address) = B160Address::from_hex(&hex) {
            Ok(Self::B160(address))
        } else if let Ok(b256) = B256Address::from_hex(&hex) {
            Ok(Self::B256(b256))
        } else {
            Err(AddressFromHexError::Invalid)
        }
    }
}

#[derive(Error, Debug)]
pub enum AddressFromStrError {
    #[error("Invalid hex provided: cannot convert to address")]
    Invalid,
}

impl FromStr for Address {
    type Err = AddressFromStrError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Ok(address) = B160Address::from_str(s) {
            Ok(Self::B160(address))
        } else if let Ok(b256) = B256Address::from_str(s) {
            Ok(Self::B256(b256))
        } else {
            Err(AddressFromStrError::Invalid)
        }
    }
}

impl Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::B160(value) => write!(f, "{value}"),
            Self::B256(value) => write!(f, "{value}"),
        }
    }
}

#[derive(Error, Debug)]
pub enum AddressFromSql {
    #[error("Invalid bytes length {0} for pool id, expected 20 or 32")]
    InvalidBytesLength(usize),
}

impl<'a> FromSql<'a> for Address {
    fn from_sql(
        ty: &tokio_postgres::types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        let bytes = <Vec<u8> as FromSql>::from_sql(ty, raw)?;
        match bytes.len() {
            20 => Ok(Self::B160(B160Address(bytes[..20].try_into().unwrap()))),
            32 => Ok(Self::B256(bytes[..32].try_into().unwrap())),
            length => Err(AddressFromSql::InvalidBytesLength(length).into()),
        }
    }

    tokio_postgres::types::accepts!(BYTEA);
}

impl ToSql for Address {
    fn to_sql(
        &self,
        ty: &tokio_postgres::types::Type,
        out: &mut alloy::primitives::bytes::BytesMut,
    ) -> Result<tokio_postgres::types::IsNull, Box<dyn std::error::Error + Sync + Send>>
    where
        Self: Sized,
    {
        match self {
            Self::B160(value) => value.to_sql(ty, out),
            Self::B256(value) => value.to_sql(ty, out),
        }
    }

    tokio_postgres::types::accepts!(BYTEA);

    tokio_postgres::types::to_sql_checked!();
}
