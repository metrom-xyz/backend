use std::{fmt::Display, str::FromStr};

use postgres_types::{FromSql, ToSql};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use utoipa::ToSchema;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Hash, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum StablecoinProtocol {
    LiquityV2,
}

#[derive(Error, Debug)]
pub enum StablecoinProtocolFromStringError {
    #[error("String {0} cannot be converted to a valid stablecoin protocol")]
    Invalid(String),
}

impl FromStr for StablecoinProtocol {
    type Err = StablecoinProtocolFromStringError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "liquity-v2" => Ok(Self::LiquityV2),
            _ => Err(StablecoinProtocolFromStringError::Invalid(
                value.to_string(),
            )),
        }
    }
}

impl Display for StablecoinProtocol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StablecoinProtocol::LiquityV2 => write!(f, "liquity-v2"),
        }
    }
}

impl<'a> FromSql<'a> for StablecoinProtocol {
    fn from_sql(
        ty: &postgres_types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(<String as FromSql>::from_sql(ty, raw)?.parse()?)
    }

    postgres_types::accepts!(VARCHAR);
}

impl ToSql for StablecoinProtocol {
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

    postgres_types::accepts!(VARCHAR);

    postgres_types::to_sql_checked!();
}
