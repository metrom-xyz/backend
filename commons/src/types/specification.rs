use serde::{Deserialize, Serialize};

use crate::{impl_from_to_sql_serde, types::address::Address};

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

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct PriceRange {
    pub from: i32,
    pub to: i32,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct Weighting {
    pub token0: u32,
    pub token1: u32,
    pub liquidity: u32,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, Default)]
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

impl_from_to_sql_serde!(KpiSpecification);
impl_from_to_sql_serde!(PriceRange);
impl_from_to_sql_serde!(Weighting);
impl_from_to_sql_serde!(Specification);
