use std::str::FromStr;

use alloy::{
    hex::{FromHex, ToHexExt},
    primitives::{Address as B160Address, B256},
};
use postgres_types::{FromSql, ToSql};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::types::address::{Address, AddressFromStrError, B256Address};

#[derive(
    Debug,
    Serialize,
    derive_more::Display,
    Deserialize,
    Copy,
    Clone,
    Eq,
    PartialEq,
    PartialOrd,
    Ord,
    Hash,
    FromSql,
    ToSql,
)]
#[serde(rename_all = "kebab-case")]
#[postgres(transparent)]
#[serde(transparent)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct AmmPoolId(pub(crate) Address);

impl AmmPoolId {
    pub fn to_base58(&self) -> String {
        self.0.to_base58()
    }
}

macro_rules! impl_to_hex_ext_item {
    ($name:ident) => {
        fn $name(&self) -> String {
            match self.0 {
                Address::B160(value) => value.$name(),
                Address::B256(value) => value.$name(),
            }
        }
    };
}

impl ToHexExt for AmmPoolId {
    impl_to_hex_ext_item!(encode_hex);
    impl_to_hex_ext_item!(encode_hex_with_prefix);
    impl_to_hex_ext_item!(encode_hex_upper);
    impl_to_hex_ext_item!(encode_hex_upper_with_prefix);
}

impl From<Address> for AmmPoolId {
    fn from(value: Address) -> Self {
        Self(value)
    }
}

impl From<B256> for AmmPoolId {
    fn from(value: B256) -> Self {
        Self(value.into())
    }
}

#[derive(Error, Debug)]
pub enum AmmPoolIdFromHexError {
    #[error("Invalid hex provided: cannot convert to address")]
    Invalid,
}

impl FromHex for AmmPoolId {
    type Error = AmmPoolIdFromHexError;

    fn from_hex<T: AsRef<[u8]>>(hex: T) -> Result<Self, Self::Error> {
        if let Ok(address) = B160Address::from_hex(&hex) {
            Ok(Self(Address::B160(address)))
        } else if let Ok(b256) = B256Address::from_hex(&hex) {
            Ok(Self(Address::B256(b256)))
        } else {
            Err(AmmPoolIdFromHexError::Invalid)
        }
    }
}

#[derive(Error, Debug)]
pub enum AmmPoolIdFromStrError {
    #[error("Invalid hex provided: cannot convert to AMM pool id")]
    Invalid(#[from] AddressFromStrError),
}

impl FromStr for AmmPoolId {
    type Err = AmmPoolIdFromStrError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Self(s.parse::<Address>()?))
    }
}
