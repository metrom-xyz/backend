use std::{
    fmt::{Debug, Display},
    str::{FromStr, Utf8Error},
};

use alloy::{
    hex::{FromHex, FromHexError, ToHexExt},
    primitives::{Address as B160Address, B256, Bytes, FixedBytes, wrap_fixed_bytes},
};
use postgres_types::{FromSql, ToSql};
use serde::{Deserialize, Deserializer, Serialize};
use thiserror::Error;

use crate::types::amm_pool_id::AmmPoolId;

wrap_fixed_bytes!(pub struct B256Address<32>;);

// this is a generalized version of an on-chain "address" representation,
// to accomodate for non-EVM chains

#[derive(Debug, Serialize, Copy, Clone, Eq, PartialEq, PartialOrd, Ord, Hash)]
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
    pub const ZERO_B160: Self = Self::B160(B160Address::ZERO);
    pub const ZERO_B256: Self = Self::B256(B256Address::ZERO);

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
            Self::B160(address) => Ok(address.0.0.as_slice().try_into()?),
            Self::B256(address) => Ok(*address),
        }
    }

    pub fn as_slice(&self) -> &[u8] {
        match self {
            Self::B160(address) => address.as_slice(),
            Self::B256(address) => address.as_slice(),
        }
    }

    pub fn to_base58(&self) -> String {
        bs58::encode(self.as_slice()).into_string()
    }
}

impl<'de> Deserialize<'de> for Address {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(serde::de::Error::custom)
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

impl From<FixedBytes<20>> for Address {
    fn from(value: FixedBytes<20>) -> Self {
        Self::B160(B160Address(value))
    }
}

impl From<hypersync_format::Address> for Address {
    fn from(value: hypersync_format::Address) -> Self {
        let b160: [u8; 20] = value.as_slice().try_into().unwrap();
        Self::B160(B160Address(b160.into()))
    }
}

impl From<&hypersync_format::Address> for Address {
    fn from(value: &hypersync_format::Address) -> Self {
        let b160: [u8; 20] = value.as_slice().try_into().unwrap();
        Self::B160(B160Address(b160.into()))
    }
}

impl From<AmmPoolId> for Address {
    fn from(value: AmmPoolId) -> Address {
        value.0
    }
}

impl From<[u8; 32]> for Address {
    fn from(value: [u8; 32]) -> Address {
        Self::B256(value.into())
    }
}

#[derive(Error, Debug)]
pub enum AddressTryIntoHypersyncFormatError {
    #[error("Tried to convert a non 160 bit address to HyperSync format")]
    B160Required,
    #[error("Invalid hex provided: cannot convert to address")]
    Invalid,
}

impl TryInto<hypersync_format::Address> for &Address {
    type Error = AddressTryIntoHypersyncFormatError;

    fn try_into(self) -> Result<hypersync_format::Address, Self::Error> {
        Ok(self
            .as_b160()
            .map_err(|_| AddressTryIntoHypersyncFormatError::B160Required)?
            .0
            .0
            .into())
    }
}

impl From<B256> for Address {
    fn from(value: B256) -> Self {
        Self::B256(B256Address(value))
    }
}

#[derive(Error, Debug)]
pub enum AddressTryFromBytesError {
    #[error("{0} bytes provided, expected a maximum oif 32")]
    TooLong(usize),
    #[error("Invalid hex provided: cannot convert to address")]
    Invalid,
}

impl TryFrom<&[u8]> for Address {
    type Error = AddressTryFromBytesError;

    fn try_from(value: &[u8]) -> Result<Self, AddressTryFromBytesError> {
        let value_len = value.len();
        if value_len > 32 {
            Err(AddressTryFromBytesError::TooLong(value_len))
        } else if value_len == 20 {
            let b160: [u8; 20] = value.try_into().unwrap();
            Ok(Self::B160(B160Address(b160.into())))
        } else {
            let start_index = 32 - value_len;
            let mut b256 = [0u8; 32];
            b256[start_index..].copy_from_slice(value);
            Ok(Self::B256(B256Address(b256.into())))
        }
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
    Invalid(#[from] AddressTryFromBytesError),
    #[error("Cannot convert provided hex to hex string")]
    Utf8Decode(#[from] Utf8Error),
    #[error("Cannot convert provided hex string to address")]
    FromStr(#[from] AddressFromStrError),
}

impl FromHex for Address {
    type Error = AddressFromHexError;

    fn from_hex<T: AsRef<[u8]>>(hex: T) -> Result<Self, Self::Error> {
        if let Ok(address) = B160Address::from_hex(&hex) {
            Ok(Self::B160(address))
        } else if let Ok(b256) = B256Address::from_hex(&hex) {
            Ok(Self::B256(b256))
        } else {
            Ok(str::from_utf8(hex.as_ref())?.parse()?)
        }
    }
}

#[derive(Error, Debug)]
pub enum AddressFromStrError {
    #[error("Invalid hex value provided: cannot convert to bytes")]
    Parse(#[from] FromHexError),
    #[error("Invalid hex value provided: cannot convert to address")]
    InvalidHex(#[from] AddressTryFromBytesError),
    #[error("Invalid format provided: cannot convert to address from neither hex nor base58")]
    InvalidFormat,
}

impl FromStr for Address {
    type Err = AddressFromStrError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let normalized = if let Some(stripped) = s.strip_prefix("0x") {
            Some(stripped)
        } else if let Some(stripped) = s.strip_prefix("\\x") {
            Some(stripped)
        } else {
            s.strip_prefix(r"\x")
        };

        if let Some(hex) = normalized {
            let mut hex = hex.to_string();
            if !hex.len().is_multiple_of(2) {
                hex.insert(0, '0');
            }
            let bytes = Vec::from_hex(hex)?;
            return Ok(bytes.as_slice().try_into()?);
        }

        if let Ok(decoded) = bs58::decode(s).into_vec() {
            return Ok(decoded.as_slice().try_into()?);
        }

        Err(AddressFromStrError::InvalidFormat)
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

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_from_hex() {
        assert_eq!(
            Address::from_hex("0xa").unwrap(),
            "0x000000000000000000000000000000000000000000000000000000000000000a"
                .parse::<Address>()
                .unwrap()
        );
    }

    #[test]
    fn test_from_str_hex_no_prefix() {
        assert!(
            "000000000000000000000000000000000000000a"
                .parse::<Address>()
                .is_err()
        );
    }

    #[test]
    fn test_from_str_base58() {
        let parsed: Address = "CjVurumkimPq7vubn7zDtgZUoeNzF8ZF3oo8zJzcWykx"
            .parse()
            .unwrap();
        assert_eq!(
            parsed,
            "0xae53a3f010e832cc4d11ac32cbe8edaea6e97749a4ed0c30468e189c594515ed"
                .parse::<Address>()
                .unwrap()
        );
    }
}
