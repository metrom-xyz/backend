use std::{fmt::Display, str::FromStr};

use postgres_types::{FromSql, ToSql};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use utoipa::ToSchema;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Hash, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum AmmLiquidity {
    Concentrated,
    FullRange,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Hash, PartialEq, Eq, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Amm {
    // Uni v3 style concentrated liquidity
    ConcentratedLiquidityV3,
    // Curve style StableSwap pool
    StableSwap,
}

impl Amm {
    pub fn liquidity_type(&self) -> AmmLiquidity {
        match self {
            Amm::ConcentratedLiquidityV3 => AmmLiquidity::Concentrated,
            Amm::StableSwap => AmmLiquidity::FullRange,
        }
    }
}

#[derive(Error, Debug)]
pub enum AmmFromStringError {
    #[error("String {0} cannot be converted to a valid AMM")]
    Invalid(String),
}

impl FromStr for Amm {
    type Err = AmmFromStringError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "concentrated-liquidity-v3" => Ok(Self::ConcentratedLiquidityV3),
            "stable-swap" => Ok(Self::StableSwap),
            _ => Err(AmmFromStringError::Invalid(value.to_string())),
        }
    }
}

impl Display for Amm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Amm::ConcentratedLiquidityV3 => write!(f, "concentrated-liquidity-v3"),
            Amm::StableSwap => write!(f, "stable-swap"),
        }
    }
}

impl<'a> FromSql<'a> for Amm {
    fn from_sql(
        ty: &postgres_types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(<String as FromSql>::from_sql(ty, raw)?.parse()?)
    }

    postgres_types::accepts!(VARCHAR);
}

impl ToSql for Amm {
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
