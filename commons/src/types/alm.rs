use std::{fmt::Display, str::FromStr};

use postgres_types::{FromSql, ToSql};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Hash, PartialEq, Eq)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "kebab-case")]
pub enum Alm {
    Steer,
    Ichi,
    Goblin,
}

#[derive(Error, Debug)]
pub enum AlmFromStringError {
    #[error("String {0} cannot be converted to a valid ALM")]
    Invalid(String),
}

impl FromStr for Alm {
    type Err = AlmFromStringError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "steer" => Ok(Self::Steer),
            "ichi" => Ok(Self::Ichi),
            "goblin" => Ok(Self::Goblin),
            _ => Err(AlmFromStringError::Invalid(value.to_string())),
        }
    }
}

impl Display for Alm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Alm::Steer => write!(f, "steer"),
            Alm::Ichi => write!(f, "ichi"),
            Alm::Goblin => write!(f, "goblin"),
        }
    }
}

impl<'a> FromSql<'a> for Alm {
    fn from_sql(
        ty: &postgres_types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(<String as FromSql>::from_sql(ty, raw)?.parse()?)
    }

    postgres_types::accepts!(VARCHAR, TEXT);
}

impl ToSql for Alm {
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
