use postgres_types::{FromSql, ToSql};
use serde::{Deserialize, Serialize};

use crate::types::address::Address;

macro_rules! impl_from_to_sql_serde {
    ($ty:ty) => {
        impl<'a> FromSql<'a> for $ty {
            fn from_sql(
                ty: &postgres_types::Type,
                raw: &'a [u8],
            ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
                Ok(serde_json::from_value::<Self>(
                    <serde_json::Value as FromSql>::from_sql(ty, raw)?,
                )?)
            }

            postgres_types::accepts!(JSONB);
        }

        impl ToSql for $ty {
            fn to_sql(
                &self,
                ty: &postgres_types::Type,
                out: &mut alloy::primitives::bytes::BytesMut,
            ) -> Result<postgres_types::IsNull, Box<dyn std::error::Error + Sync + Send>>
            where
                Self: Sized,
            {
                serde_json::to_value(self)?.to_sql(ty, out)
            }

            postgres_types::accepts!(JSONB);

            postgres_types::to_sql_checked!();
        }
    };
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "metric")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub enum KpiGoal {
    #[serde(rename_all = "camelCase")]
    RangePoolTvl {
        lower_usd_target: f64,
        upper_usd_target: f64,
    },
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
#[serde(rename_all = "camelCase")]
pub struct KpiSpecification {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum_payout_percentage: Option<f64>,
    pub goal: KpiGoal,
}

impl_from_to_sql_serde!(KpiSpecification);

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct PriceRange {
    pub from: i32,
    pub to: i32,
}

impl_from_to_sql_serde!(PriceRange);

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct Weighting {
    pub token0: u32,
    pub token1: u32,
    pub liquidity: u32,
}

impl_from_to_sql_serde!(Weighting);

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Specification {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub whitelist: Option<Vec<Address>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blacklist: Option<Vec<Address>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kpi: Option<KpiSpecification>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_range: Option<PriceRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weighting: Option<Weighting>,
}

impl_from_to_sql_serde!(Specification);
