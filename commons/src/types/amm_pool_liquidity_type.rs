use std::{fmt::Display, str::FromStr};

use postgres_types::{FromSql, ToSql};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Hash, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub enum AmmPoolLiquidityType {
    Concentrated,
    FullRange,
}

#[derive(Error, Debug)]
pub enum AmmPoolLiquidityTypeFromStringError {
    #[error("String {0} cannot be converted to a valid AMM pool liquidity type")]
    Invalid(String),
}

impl FromStr for AmmPoolLiquidityType {
    type Err = AmmPoolLiquidityTypeFromStringError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "concentrated" => Ok(Self::Concentrated),
            "full-range" => Ok(Self::FullRange),
            _ => Err(AmmPoolLiquidityTypeFromStringError::Invalid(
                value.to_string(),
            )),
        }
    }
}

impl Display for AmmPoolLiquidityType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Concentrated => write!(f, "concentrated"),
            Self::FullRange => write!(f, "full-range"),
        }
    }
}

impl<'a> FromSql<'a> for AmmPoolLiquidityType {
    fn from_sql(
        ty: &postgres_types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(<String as FromSql>::from_sql(ty, raw)?.parse()?)
    }

    postgres_types::accepts!(VARCHAR, TEXT);
}

impl ToSql for AmmPoolLiquidityType {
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
