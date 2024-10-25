use alloy::primitives::Address;
use postgres_types::{FromSql, ToSql};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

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

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, ToSchema)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "metric")]
pub enum KpiGoal {
    #[serde(rename_all = "camelCase")]
    RangePoolTvl {
        lower_usd_target: f64,
        upper_usd_target: f64,
    },
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KpiSpecification {
    pub minimum_payout_percentage: Option<f64>,
    pub goal: KpiGoal,
}

impl_from_to_sql_serde!(KpiSpecification);

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Specification {
    #[schema(value_type = Vec<String>, max_items = 20, pattern = "^0x[a-fA-F0-9]{40}$")]
    pub whitelist: Option<Vec<Address>>,
    #[schema(value_type = Vec<String>, max_items = 20, pattern = "^0x[a-fA-F0-9]{40}$")]
    pub blacklist: Option<Vec<Address>>,
    pub kpi: Option<KpiSpecification>,
}

impl_from_to_sql_serde!(Specification);
