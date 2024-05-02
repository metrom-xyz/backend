use std::{
    fmt::{Display, Formatter},
    str::FromStr,
};

use derive_more::Deref;
use diesel::{
    deserialize::{self, FromSql, FromSqlRow},
    expression::AsExpression,
    pg::{Pg, PgValue},
    serialize::{self, ToSql},
    sql_types::Bytea,
};
use rustc_hex::{FromHex, ToHex};
use thiserror::Error;

#[derive(FromSqlRow, AsExpression, Debug, Clone, Eq, PartialEq, Hash, PartialOrd, Ord, Deref)]
#[diesel(sql_type = Bytea)]
pub struct Bytes(Vec<u8>);

impl Bytes {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub fn to_bytes32(self) -> Option<[u8; 32]> {
        if self.0.len() > 32 {
            None
        } else {
            let out: [u8; 32] = self.0.try_into().unwrap();
            Some(out)
        }
    }
}

impl FromStr for Bytes {
    type Err = rustc_hex::FromHexError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let value = if value.starts_with("0x") {
            &value[2..]
        } else {
            value
        };

        Ok(Self(value.from_hex()?))
    }
}

impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        self.0.as_slice()
    }
}

impl Display for Bytes {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        let as_str: String = self.0.as_slice().to_hex();
        write!(f, "{}", as_str)
    }
}

impl FromSql<Bytea, Pg> for Bytes {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        let value = <Vec<u8> as FromSql<Bytea, Pg>>::from_sql(bytes)?;
        Ok(Self(value))
    }
}

impl ToSql<Bytea, Pg> for Bytes {
    fn to_sql<'b>(&'b self, out: &mut serialize::Output<'b, '_, Pg>) -> serialize::Result {
        <Vec<u8> as ToSql<Bytea, Pg>>::to_sql(&self.0, &mut out.reborrow())
    }
}

#[derive(FromSqlRow, AsExpression, Debug, Clone, Eq, PartialEq, Hash, PartialOrd, Ord, Deref)]
#[diesel(sql_type = Bytea)]
pub struct Bytes32([u8; 32]);

impl Bytes32 {
    pub fn new(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn zero() -> Self {
        Self([0; 32])
    }

    pub fn concat(&self, other: &Bytes32) -> Bytes {
        let out: Vec<u8> = [self.0, other.0].concat();
        Bytes::new(out)
    }
}

#[derive(Error, Debug)]
pub enum Bytes32FromStrError {
    #[error("Malformed hex string")]
    FromHex(#[source] rustc_hex::FromHexError),
    #[error("Invalid bytes length {0}")]
    InvalidLength(usize),
}

impl FromStr for Bytes32 {
    type Err = Bytes32FromStrError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let value = if value.starts_with("0x") {
            &value[2..]
        } else {
            value
        };

        let value: Vec<u8> = value.from_hex().map_err(Bytes32FromStrError::FromHex)?;
        let value_len = value.len();
        if value_len > 64 {
            Err(Bytes32FromStrError::InvalidLength(value_len))?
        } else {
            Ok(Self(value.try_into().unwrap()))
        }
    }
}

impl Display for Bytes32 {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        let as_str: String = self.0.to_hex();
        write!(f, "{}", as_str)
    }
}

#[derive(Error, Debug)]
pub enum Bytes32FromSqlError {
    #[error("Could not convert bytes vector to bytes32: invalid length")]
    InvalidLength,
}

impl FromSql<Bytea, Pg> for Bytes32 {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        let value = <Vec<u8> as FromSql<Bytea, Pg>>::from_sql(bytes)?;
        if value.len() > 32 {
            Err(Bytes32FromSqlError::InvalidLength)?
        } else {
            let out: [u8; 32] = value.try_into().unwrap();
            Ok(Self(out))
        }
    }
}

impl ToSql<Bytea, Pg> for Bytes32 {
    fn to_sql<'b>(&'b self, out: &mut serialize::Output<'b, '_, Pg>) -> serialize::Result {
        <Vec<u8> as ToSql<Bytea, Pg>>::to_sql(&self.0.to_vec(), &mut out.reborrow())
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_from_str_invalid() {
        assert!("z".parse::<Bytes>().is_err());
    }

    #[test]
    fn test_from_str() {
        // empty string
        assert_eq!("".parse::<Bytes>().unwrap(), Bytes::new(vec![]));

        // without 0x prefix
        assert_eq!(
            "1234a0".parse::<Bytes>().unwrap(),
            Bytes::new(vec![18u8, 52u8, 160u8])
        );

        // with 0x prefix
        assert_eq!(
            "0x1234".parse::<Bytes>().unwrap(),
            Bytes::new(vec![18u8, 52u8])
        );
    }

    #[test]
    fn test_display() {
        // empty bytes
        let value = "".parse::<Bytes>().unwrap();
        assert_eq!(format!("{:#}", value), "");
        assert_eq!(format!("{}", value), "");

        // with 0x prefix
        let value = "0x1234".parse::<Bytes>().unwrap();
        assert_eq!(format!("{:#}", value), "1234");
        assert_eq!(format!("{}", value), "1234");

        // without 0x prefix
        let value_str = "1234";
        let value = value_str.parse::<Bytes>().unwrap();
        assert_eq!(format!("{:#}", value), value_str);
        assert_eq!(format!("{}", value), value_str);
    }
}
