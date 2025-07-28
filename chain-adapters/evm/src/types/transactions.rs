use alloy::{primitives::B256, rpc::types::TransactionRequest};
use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use tokio_postgres::types::{FromSql, ToSql};

#[derive(Debug)]
pub struct Transaction {
    pub hash: B256,
    pub nonce: i32,
    pub body: Tx,
    pub broadcasted_at: NaiveDateTime,
}

#[derive(Debug)]
pub struct UpdatedTransaction {
    pub old_hash: B256,
    pub new_hash: B256,
    pub new_body: Tx,
    pub new_broadcasted_at: NaiveDateTime,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tx(pub TransactionRequest);

impl<'a> FromSql<'a> for Tx {
    fn from_sql(
        ty: &tokio_postgres::types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(serde_json::from_value::<Self>(
            <serde_json::Value as FromSql>::from_sql(ty, raw)?,
        )?)
    }

    tokio_postgres::types::accepts!(JSONB);
}

impl ToSql for Tx {
    fn to_sql(
        &self,
        ty: &tokio_postgres::types::Type,
        out: &mut alloy::primitives::bytes::BytesMut,
    ) -> Result<tokio_postgres::types::IsNull, Box<dyn std::error::Error + Sync + Send>>
    where
        Self: Sized,
    {
        serde_json::to_value(self)?.to_sql(ty, out)
    }

    tokio_postgres::types::accepts!(JSONB);

    tokio_postgres::types::to_sql_checked!();
}
