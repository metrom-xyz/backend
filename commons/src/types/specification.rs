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
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct KpiDistribution {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum_payout_percentage: Option<f64>,
    pub goal: KpiGoal,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct FixedDistribution {
    pub apr: f64,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "type")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub enum Distribution {
    Variable,
    Kpi(KpiDistribution),
    Fixed(FixedDistribution),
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

#[derive(Serialize, Debug, PartialEq, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct Specification {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub whitelist: Option<Vec<Address>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blacklist: Option<Vec<Address>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_range: Option<PriceRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weighting: Option<Weighting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distribution: Option<Distribution>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpecificationHelper {
    whitelist: Option<Vec<Address>>,
    blacklist: Option<Vec<Address>>,
    kpi: Option<KpiDistribution>,
    price_range: Option<PriceRange>,
    weighting: Option<Weighting>,
    distribution: Option<Distribution>,
}

impl<'de> Deserialize<'de> for Specification {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let helper = SpecificationHelper::deserialize(deserializer)?;

        let distribution = match helper.distribution {
            Some(d) => Some(d),
            None => helper.kpi.map(Distribution::Kpi),
        };

        Ok(Specification {
            whitelist: helper.whitelist,
            blacklist: helper.blacklist,
            price_range: helper.price_range,
            weighting: helper.weighting,
            distribution,
        })
    }
}

impl_from_to_sql_serde!(KpiDistribution);
impl_from_to_sql_serde!(FixedDistribution);
impl_from_to_sql_serde!(Distribution);
impl_from_to_sql_serde!(PriceRange);
impl_from_to_sql_serde!(Weighting);
impl_from_to_sql_serde!(Specification);
