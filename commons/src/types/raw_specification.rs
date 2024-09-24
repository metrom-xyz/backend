use diesel::{
    deserialize::{FromSql, FromSqlRow},
    expression::AsExpression,
    pg::{Pg, PgValue},
    serialize::ToSql,
    sql_types::Jsonb,
};
use serde::{Deserialize, Serialize};

use super::Address;

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "metric")]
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
    pub minimum_payout_percentage: Option<f64>,
    pub goal: KpiGoal,
}

#[derive(Serialize, Deserialize, FromSqlRow, AsExpression, Debug, PartialEq, Clone)]
#[serde(rename_all = "camelCase")]
#[diesel(sql_type = Jsonb)]
pub struct RawSpecification {
    pub whitelist: Option<Vec<Address>>,
    pub blacklist: Option<Vec<Address>>,
    pub kpi: Option<KpiSpecification>,
}

impl FromSql<Jsonb, Pg> for RawSpecification {
    fn from_sql(bytes: PgValue) -> diesel::deserialize::Result<Self> {
        let value = <serde_json::Value as FromSql<Jsonb, Pg>>::from_sql(bytes)?;
        Ok(serde_json::from_value(value)?)
    }
}

impl ToSql<Jsonb, Pg> for RawSpecification {
    fn to_sql(&self, out: &mut diesel::serialize::Output<Pg>) -> diesel::serialize::Result {
        let value = serde_json::to_value(self)?;
        <serde_json::Value as ToSql<Jsonb, Pg>>::to_sql(&value, &mut out.reborrow())
    }
}
