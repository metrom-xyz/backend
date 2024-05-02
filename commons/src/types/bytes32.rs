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

use crate::Bytes;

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

    pub fn as_slice(&self) -> &[u8; 32] {
        &self.0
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

        let mut value: Vec<u8> = value.from_hex().map_err(Bytes32FromStrError::FromHex)?;
        let value_len = value.len();
        if value_len == 0 {
            Ok(Self([0u8; 32]))
        } else if value_len > 32 {
            Err(Bytes32FromStrError::InvalidLength(value_len))?
        } else {
            for _ in 0..32 - value_len {
                value.insert(0, 0)
            }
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
        assert!("z".parse::<Bytes32>().is_err());
    }

    #[test]
    fn test_from_str() {
        // empty string
        assert_eq!("".parse::<Bytes32>().unwrap(), Bytes32::new([0u8; 32]));

        // less than 32 bytes
        let mut expected = [0u8; 32];
        expected[29] = 1;
        expected[30] = 1;
        expected[31] = 1;
        assert_eq!("010101".parse::<Bytes32>().unwrap(), Bytes32::new(expected));

        // without 0x prefix
        assert_eq!(
            "0101010101010101010101010101010101010101010101010101010101010101"
                .parse::<Bytes32>()
                .unwrap(),
            Bytes32::new([1u8; 32])
        );

        // with 0x prefix
        assert_eq!(
            "0101010101010101010101010101010101010101010101010101010101010101"
                .parse::<Bytes32>()
                .unwrap(),
            Bytes32::new([1u8; 32])
        );
    }

    #[test]
    fn test_display() {
        // empty bytes
        let value = "".parse::<Bytes32>().unwrap();
        assert_eq!(
            format!("{:#}", value),
            "0000000000000000000000000000000000000000000000000000000000000000"
        );
        assert_eq!(
            format!("{}", value),
            "0000000000000000000000000000000000000000000000000000000000000000"
        );

        // with 0x prefix
        let value = "0x1234".parse::<Bytes32>().unwrap();
        assert_eq!(
            format!("{:#}", value),
            "0000000000000000000000000000000000000000000000000000000000001234"
        );
        assert_eq!(
            format!("{}", value),
            "0000000000000000000000000000000000000000000000000000000000001234"
        );

        // without 0x prefix
        let value_str = "0000000000000000000000000000000000000000000000000000000000001234";
        let value = value_str.parse::<Bytes32>().unwrap();
        assert_eq!(format!("{:#}", value), value_str);
        assert_eq!(format!("{}", value), value_str);
    }
}
