use std::fmt::{Display, Formatter};

use derive_more::{Deref, FromStr};
use diesel::{
    deserialize::{self, FromSql, FromSqlRow},
    expression::AsExpression,
    pg::{Pg, PgValue},
    serialize::{self, ToSql},
    sql_types::Bytea,
};
use ethers::{types::Address as EthersAddress, utils::hex::ToHexExt};
use serde::{Deserialize, Serialize};

#[derive(
    Serialize,
    Deserialize,
    FromSqlRow,
    AsExpression,
    Deref,
    FromStr,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Clone,
    Copy,
)]
#[diesel(sql_type = Bytea)]
pub struct Address(pub EthersAddress);

impl Display for Address {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.encode_hex_with_prefix())
    }
}

impl FromSql<Bytea, Pg> for Address {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        let value = <Vec<u8> as FromSql<Bytea, Pg>>::from_sql(bytes)?;
        Ok(Address(EthersAddress::from_slice(value.as_slice())))
    }
}

impl ToSql<Bytea, Pg> for Address {
    fn to_sql<'b>(&'b self, out: &mut serialize::Output<'b, '_, Pg>) -> serialize::Result {
        let value = self.0.as_bytes();
        <&[u8] as ToSql<Bytea, Pg>>::to_sql(&value, &mut out.reborrow())
    }
}
