use std::{fmt::Display, str::FromStr};

use postgres_types::{FromSql, ToSql};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Hash, PartialEq, Eq)]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
#[serde(rename_all = "kebab-case")]
pub enum Amm {
    UniswapV3,
    AlgebraIntegral,
    Croc,
    Carbon,
    Nuri,
    Velodrome,
    PancakeV3,
    Izumi,
    Curve,
    BalancerV3,
    Lithos,
    Hyperion,
    Thala,
    Stabull,
    UniswapV4,
    Orca,
    Cetus,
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
            "uniswap-v3" => Ok(Self::UniswapV3),
            "algebra-integral" => Ok(Self::AlgebraIntegral),
            "croc" => Ok(Self::Croc),
            "carbon" => Ok(Self::Carbon),
            "nuri" => Ok(Self::Nuri),
            "velodrome" => Ok(Self::Velodrome),
            "pancake-v3" => Ok(Self::PancakeV3),
            "izumi" => Ok(Self::Izumi),
            "curve" => Ok(Self::Curve),
            "balancer-v3" => Ok(Self::BalancerV3),
            "lithos" => Ok(Self::Lithos),
            "hyperion" => Ok(Self::Hyperion),
            "thala" => Ok(Self::Thala),
            "stabull" => Ok(Self::Stabull),
            "uniswap-v4" => Ok(Self::UniswapV4),
            "orca" => Ok(Self::Orca),
            "cetus" => Ok(Self::Cetus),
            _ => Err(AmmFromStringError::Invalid(value.to_string())),
        }
    }
}

impl Display for Amm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Amm::UniswapV3 => write!(f, "uniswap-v3"),
            Amm::AlgebraIntegral => write!(f, "algebra-integral"),
            Amm::Croc => write!(f, "croc"),
            Amm::Carbon => write!(f, "carbon"),
            Amm::Nuri => write!(f, "nuri"),
            Amm::Velodrome => write!(f, "velodrome"),
            Amm::PancakeV3 => write!(f, "pancake-v3"),
            Amm::Izumi => write!(f, "izumi"),
            Amm::Curve => write!(f, "curve"),
            Amm::BalancerV3 => write!(f, "balancer-v3"),
            Amm::Lithos => write!(f, "lithos"),
            Amm::Hyperion => write!(f, "hyperion"),
            Amm::Thala => write!(f, "thala"),
            Amm::Stabull => write!(f, "stabull"),
            Amm::UniswapV4 => write!(f, "uniswap-v4"),
            Amm::Orca => write!(f, "orca"),
            Amm::Cetus => write!(f, "cetus"),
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

    postgres_types::accepts!(VARCHAR, TEXT);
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

    postgres_types::accepts!(VARCHAR, TEXT);

    postgres_types::to_sql_checked!();
}
