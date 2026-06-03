use std::{fmt::Display, str::FromStr};

use postgres_types::{FromSql, ToSql};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::types::address::Address;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Hash, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub enum ChainType {
    Evm,
    Aptos,
    Svm,
    Sui,
}

impl ChainType {
    pub const fn zero_address(&self) -> Address {
        match self {
            ChainType::Evm => Address::ZERO_B160,
            ChainType::Aptos => Address::ZERO_B256,
            ChainType::Svm => Address::ZERO_B256,
            ChainType::Sui => Address::ZERO_B256,
        }
    }
}

#[derive(Error, Debug)]
pub enum ChainTypeFromStringError {
    #[error("String {0} cannot be converted to a valid chain type")]
    Invalid(String),
}

impl FromStr for ChainType {
    type Err = ChainTypeFromStringError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "evm" => Ok(Self::Evm),
            "aptos" => Ok(Self::Aptos),
            "svm" => Ok(Self::Svm),
            "sui" => Ok(Self::Sui),
            _ => Err(ChainTypeFromStringError::Invalid(value.to_string())),
        }
    }
}

impl Display for ChainType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ChainType::Evm => write!(f, "evm"),
            ChainType::Aptos => write!(f, "aptos"),
            ChainType::Svm => write!(f, "svm"),
            ChainType::Sui => write!(f, "sui"),
        }
    }
}

impl<'a> FromSql<'a> for ChainType {
    fn from_sql(
        ty: &postgres_types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(<String as FromSql>::from_sql(ty, raw)?.parse()?)
    }

    postgres_types::accepts!(VARCHAR, TEXT);
}

impl ToSql for ChainType {
    fn to_sql(
        &self,
        ty: &postgres_types::Type,
        out: &mut alloy::primitives::bytes::BytesMut,
    ) -> Result<postgres_types::IsNull, Box<dyn std::error::Error + Sync + Send>>
    where
        Self: Sized,
    {
        self.to_string().to_sql(ty, out)
    }

    postgres_types::accepts!(VARCHAR, TEXT);

    postgres_types::to_sql_checked!();
}
