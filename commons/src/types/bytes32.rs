use std::{
    fmt::{self, Debug, Display, Formatter},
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
use serde::de;
use thiserror::Error;

use crate::types::Bytes;

#[derive(FromSqlRow, Copy, AsExpression, Clone, Eq, PartialEq, Hash, PartialOrd, Ord, Deref)]
#[diesel(sql_type = Bytea)]
pub struct Bytes32([u8; 32]);

impl Bytes32 {
    pub fn new(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    pub fn zero() -> Self {
        Self([0; 32])
    }

    pub fn is_zero(&self) -> bool {
        self.0 == [0u8; 32]
    }

    pub fn concat(&self, other: &Bytes32) -> Bytes {
        let out: Vec<u8> = [self.0, other.0].concat();
        Bytes::new(out)
    }

    pub fn as_slice(&self) -> &[u8; 32] {
        &self.0
    }
}

impl Into<String> for Bytes32 {
    fn into(self) -> String {
        self.to_string()
    }
}

impl serde::Serialize for Bytes32 {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> serde::Deserialize<'de> for Bytes32 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct Bytes32Visitor;

        impl<'de> de::Visitor<'de> for Bytes32Visitor {
            type Value = Bytes32;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a bytes32-like string")
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(value
                    .parse::<Bytes32>()
                    .map_err(|err| E::custom(format!("invalid string {}: {}", value, err)))?)
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(value
                    .parse::<Bytes32>()
                    .map_err(|err| E::custom(format!("invalid string {}: {}", value, err)))?)
            }
        }

        deserializer.deserialize_any(Bytes32Visitor)
    }
}

#[derive(Error, Debug)]
pub enum Bytes32FromBytesError {
    #[error("Invalid bytes length {0}")]
    InvalidLength(usize),
}

impl TryFrom<Bytes> for Bytes32 {
    type Error = Bytes32FromBytesError;

    fn try_from(value: Bytes) -> Result<Self, Self::Error> {
        let mut value = value.as_ref().to_vec();
        let value_len = value.len();
        if value_len == 0 {
            Ok(Self([0u8; 32]))
        } else if value_len > 32 {
            Err(Bytes32FromBytesError::InvalidLength(value_len))?
        } else {
            for _ in 0..32 - value_len {
                value.insert(0, 0)
            }
            Ok(Self(value.try_into().unwrap()))
        }
    }
}

#[derive(Error, Debug)]
pub enum Bytes32FromStringError {
    #[error("Malformed hex string")]
    FromHex(#[source] rustc_hex::FromHexError),
    #[error("Invalid value length {0}")]
    InvalidLength(usize),
}

impl FromStr for Bytes32 {
    type Err = Bytes32FromStringError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let value = if value.starts_with("0x") {
            &value[2..]
        } else {
            value
        };

        let value_len = value.len();
        if value_len > 64 || value_len % 2 == 1 {
            Err(Bytes32FromStringError::InvalidLength(value_len))?
        } else {
            let value: Vec<u8> = value.from_hex().map_err(Bytes32FromStringError::FromHex)?;
            let mut out = [0u8; 32];
            for (i, byte) in value.into_iter().rev().enumerate() {
                out[31 - i] = byte;
            }
            Ok(Self(out))
        }
    }
}

impl Display for Bytes32 {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        let as_str: String = self.0.to_hex();
        write!(f, "0x{}", as_str)
    }
}

impl Debug for Bytes32 {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        let as_str: String = self.0.to_hex();
        write!(f, "0x{}", as_str)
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

        let mut expected = [0u8; 32];
        expected[0] = 1;
        expected[1] = 2;
        expected[2] = 3;
        assert_eq!(
            "0102030000000000000000000000000000000000000000000000000000000000"
                .parse::<Bytes32>()
                .unwrap(),
            Bytes32::new(expected)
        );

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
            "0x0000000000000000000000000000000000000000000000000000000000000000"
        );
        assert_eq!(
            format!("{}", value),
            "0x0000000000000000000000000000000000000000000000000000000000000000"
        );

        // with 0x prefix
        let value = "0x1234".parse::<Bytes32>().unwrap();
        assert_eq!(
            format!("{:#}", value),
            "0x0000000000000000000000000000000000000000000000000000000000001234"
        );
        assert_eq!(
            format!("{}", value),
            "0x0000000000000000000000000000000000000000000000000000000000001234"
        );

        // without 0x prefix
        let value_str = "0x0000000000000000000000000000000000000000000000000000000000001234";
        let value = value_str.parse::<Bytes32>().unwrap();
        assert_eq!(format!("{:#}", value), value_str);
        assert_eq!(format!("{}", value), value_str);
    }

    #[test]
    fn test_debug() {
        // empty bytes
        let value = "".parse::<Bytes32>().unwrap();
        assert_eq!(
            format!("{:?}", value),
            "0x0000000000000000000000000000000000000000000000000000000000000000"
        );
        assert_eq!(
            format!("{}", value),
            "0x0000000000000000000000000000000000000000000000000000000000000000"
        );

        // with 0x prefix
        let value = "0x1234".parse::<Bytes32>().unwrap();
        assert_eq!(
            format!("{:?}", value),
            "0x0000000000000000000000000000000000000000000000000000000000001234"
        );
        assert_eq!(
            format!("{}", value),
            "0x0000000000000000000000000000000000000000000000000000000000001234"
        );

        // without 0x prefix
        let value_str = "0x0000000000000000000000000000000000000000000000000000000000001234";
        let value = value_str.parse::<Bytes32>().unwrap();
        assert_eq!(format!("{:?}", value), value_str);
        assert_eq!(format!("{}", value), value_str);
    }

    #[test]
    fn test_serialize_json() {
        // empty
        let value = "";
        let serialized = serde_json::to_string(&value.parse::<Bytes32>().unwrap()).unwrap();
        assert_eq!(
            serialized,
            format!("\"0x0000000000000000000000000000000000000000000000000000000000000000\"")
        );

        // non-zero without prefix
        let value = "03";
        let serialized = serde_json::to_string(&value.parse::<Bytes32>().unwrap()).unwrap();
        assert_eq!(
            serialized,
            format!("\"0x0000000000000000000000000000000000000000000000000000000000000003\"")
        );

        // non-zero with prefix
        let value = "0x01";
        let serialized = serde_json::to_string(&value.parse::<Bytes32>().unwrap()).unwrap();
        assert_eq!(
            serialized,
            format!("\"0x0000000000000000000000000000000000000000000000000000000000000001\"")
        );
    }

    #[test]
    fn test_deserialize_json() {
        // missing quotes
        let value = "1562";
        assert!(serde_json::from_str::<Bytes32>(value).is_err_and(|err| err.is_data()));

        // zero
        let value = "0000000000000000000000000000000000000000000000000000000000000000";
        let deserialized: Bytes32 = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<Bytes32>().unwrap());

        // without prefix
        let value = "1000000000000000000000000000000000000000000000000000000000000000";
        let deserialized: Bytes32 = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<Bytes32>().unwrap());

        // with prefix
        let value = "0x1000000000000000000000000000000000000000000000000000000000000000";
        let deserialized: Bytes32 = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<Bytes32>().unwrap());

        // invalid length
        let value = "0x200";
        assert!(serde_json::from_str::<Bytes32>(&format!("\"{value}\""))
            .is_err_and(|err| err.is_data()));

        // length too short
        let value = "0x200040";
        assert_eq!(
            serde_json::from_str::<Bytes32>(&format!("\"{value}\"")).unwrap(),
            value.parse::<Bytes32>().unwrap()
        );

        // invalid characters
        let value = "foo";
        assert!(serde_json::from_str::<Bytes32>(&format!("\"{value}\""))
            .is_err_and(|err| err.is_data()));
    }

    #[test]
    fn test_from_bytes() {
        // empty bytes
        let bytes32: Bytes32 = Bytes::empty().try_into().unwrap();
        assert_eq!(bytes32, Bytes32::zero());

        // zero bytes with less than 32 in length
        let bytes32: Bytes32 = Bytes::new(vec![0u8; 10]).try_into().unwrap();
        assert_eq!(bytes32, Bytes32::zero());

        // zero bytes with 32 in length
        let bytes32: Bytes32 = Bytes::new(vec![0u8; 32]).try_into().unwrap();
        assert_eq!(bytes32, Bytes32::zero());

        // non-zero bytes with less than 32 in length
        let bytes32: Bytes32 = Bytes::new(vec![1u8; 10]).try_into().unwrap();
        assert_eq!(
            bytes32,
            "0000000000000000000000000000000000000000000001010101010101010101"
                .parse::<Bytes32>()
                .unwrap()
        );

        // non-zero bytes with 32 in length
        let bytes32: Bytes32 = Bytes::new(vec![2u8; 32]).try_into().unwrap();
        assert_eq!(
            bytes32,
            "0202020202020202020202020202020202020202020202020202020202020202"
                .parse::<Bytes32>()
                .unwrap()
        );

        // more than 32 bytes
        let bytes32: Result<Bytes32, Bytes32FromBytesError> = Bytes::new(vec![2u8; 33]).try_into();
        assert!(bytes32.is_err());
    }
}
