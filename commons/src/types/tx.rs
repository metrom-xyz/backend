use alloy::rpc::types::TransactionRequest;
use postgres_types::{FromSql, ToSql};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tx(pub TransactionRequest);

impl<'a> FromSql<'a> for Tx {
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

impl ToSql for Tx {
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
