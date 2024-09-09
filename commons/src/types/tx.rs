use alloy::rpc::types::TransactionRequest;
use derive_more::{Deref, DerefMut};
use diesel::{
    deserialize::{self, FromSql, FromSqlRow},
    expression::AsExpression,
    pg::{Pg, PgValue},
    serialize::{self, ToSql},
    sql_types::Jsonb,
};
use serde::{Deserialize, Serialize};

#[derive(
    FromSqlRow, AsExpression, Deref, DerefMut, Debug, Clone, PartialEq, Serialize, Deserialize,
)]
#[diesel(sql_type = Jsonb)]
pub struct Tx(pub TransactionRequest);

impl FromSql<Jsonb, Pg> for Tx {
    fn from_sql(value: PgValue) -> deserialize::Result<Self> {
        let value = <serde_json::Value as FromSql<Jsonb, Pg>>::from_sql(value)?;
        Ok(serde_json::from_value(value)?)
    }
}

impl ToSql<Jsonb, Pg> for Tx {
    fn to_sql<'b>(&'b self, out: &mut serialize::Output<'b, '_, Pg>) -> serialize::Result {
        let value = serde_json::to_value(self)?;
        <serde_json::Value as ToSql<Jsonb, Pg>>::to_sql(&value, &mut out.reborrow())
    }
}
