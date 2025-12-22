use std::{fmt::Display, str::FromStr};

use chrono::{DateTime, Utc};
use postgres_types::{FromSql, ToSql};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Hash, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum SupportedAmm {
    Croc,
    Curve,
    Nuri,
    Velodrome,
    UniswapV3,
    Lithos,
    BalancerV3,
}

impl FromStr for SupportedAmm {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "croc" => Ok(Self::Croc),
            "curve" => Ok(Self::Curve),
            "nuri" => Ok(Self::Nuri),
            "velodrome" => Ok(Self::Velodrome),
            "uniswap-v3" => Ok(Self::UniswapV3),
            "lithos" => Ok(Self::Lithos),
            "balancer-v3" => Ok(Self::BalancerV3),
            _ => anyhow::bail!("String {value} cannot be converted to a valid AMM"),
        }
    }
}

impl Display for SupportedAmm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SupportedAmm::Croc => write!(f, "croc"),
            SupportedAmm::Curve => write!(f, "curve"),
            SupportedAmm::Nuri => write!(f, "nuri"),
            SupportedAmm::Velodrome => write!(f, "velodrome"),
            SupportedAmm::UniswapV3 => write!(f, "uniswap-v3"),
            SupportedAmm::Lithos => write!(f, "lithos"),
            SupportedAmm::BalancerV3 => write!(f, "balancer-v3"),
        }
    }
}

impl<'a> FromSql<'a> for SupportedAmm {
    fn from_sql(
        ty: &postgres_types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(<String as FromSql>::from_sql(ty, raw)?.parse()?)
    }

    postgres_types::accepts!(VARCHAR);
}

impl ToSql for SupportedAmm {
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiquidityLandPosition {
    pub wallet_address: String,
    pub date: DateTime<Utc>,
}
