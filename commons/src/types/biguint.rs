use std::{fmt, sync::LazyLock};

use alloy::primitives::U256;
use bigdecimal::BigDecimal as DieselBigDecimal;
use chrono::{DateTime, NaiveDateTime};
use derive_more::{
    Add, AddAssign, Deref, DerefMut, Display, Div, DivAssign, FromStr, Mul, MulAssign, Sub,
    SubAssign,
};
use diesel::{
    deserialize::{self, FromSql, FromSqlRow},
    expression::AsExpression,
    pg::{Pg, PgValue},
    serialize::{self, ToSql},
    sql_types::Numeric,
};
use num::{
    bigint::{BigUint as NumBigUint, ToBigInt},
    traits::{FromBytes, FromPrimitive, ToPrimitive},
};
use serde::de;
use thiserror::Error;

use super::bigint::BigInt;

pub static BU_0: LazyLock<BigUint> = LazyLock::new(|| "0".parse::<BigUint>().unwrap());
pub static BU_1: LazyLock<BigUint> = LazyLock::new(|| "1".parse::<BigUint>().unwrap());

#[derive(
    FromSqlRow,
    Hash,
    AsExpression,
    Deref,
    DerefMut,
    Display,
    FromStr,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Clone,
    Add,
    AddAssign,
    Sub,
    SubAssign,
    Mul,
    MulAssign,
    Div,
    DivAssign,
)]
#[mul(forward)]
#[mul_assign(forward)]
#[div(forward)]
#[div_assign(forward)]
#[diesel(sql_type = Numeric)]
pub struct BigUint(pub NumBigUint);

impl BigUint {
    pub fn to_big_endian_bytes(&self) -> Vec<u8> {
        self.0.to_bytes_be()
    }
}

impl serde::Serialize for BigUint {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.0.to_string())
    }
}

impl From<i64> for BigUint {
    fn from(value: i64) -> Self {
        Self(NumBigUint::from_i64(value).unwrap())
    }
}

impl From<u64> for BigUint {
    fn from(value: u64) -> Self {
        Self(NumBigUint::from_u64(value).unwrap())
    }
}

#[derive(Error, Debug)]
pub enum NaiveDateTimeFromBigUintError {
    #[error("Could not convert timestamp {0} to i64")]
    ToPrimitive(BigUint),
    #[error("The passed timestamp {0} is invalid")]
    Invalid(BigUint),
}

impl TryInto<NaiveDateTime> for BigUint {
    type Error = NaiveDateTimeFromBigUintError;

    fn try_into(self) -> Result<NaiveDateTime, Self::Error> {
        Ok(DateTime::from_timestamp(
            self.clone()
                .to_i64()
                .ok_or(NaiveDateTimeFromBigUintError::ToPrimitive(self.clone()))?,
            0,
        )
        .ok_or(NaiveDateTimeFromBigUintError::Invalid(self))?
        .naive_utc())
    }
}

#[derive(Error, Debug)]
pub enum BigUintFromBigIntError {
    #[error("The number is negative")]
    Negative,
}

impl TryFrom<BigInt> for BigUint {
    type Error = BigUintFromBigIntError;

    fn try_from(value: BigInt) -> Result<Self, Self::Error> {
        Ok(Self(
            value.to_biguint().ok_or(BigUintFromBigIntError::Negative)?,
        ))
    }
}

impl From<U256> for BigUint {
    fn from(value: U256) -> Self {
        Self(NumBigUint::from_be_bytes(&value.to_be_bytes::<32>()))
    }
}

#[derive(Error, Debug)]
pub enum BigUintFromI32Error {
    #[error("The number {0} is negative")]
    Negative(i32),
}

impl TryFrom<i32> for BigUint {
    type Error = BigUintFromI32Error;

    fn try_from(value: i32) -> Result<Self, Self::Error> {
        Ok(Self(
            NumBigUint::from_i32(value).ok_or(BigUintFromI32Error::Negative(value))?,
        ))
    }
}

#[derive(Error, Debug)]
pub enum U256FromBigUintError {
    #[error("The number is too large")]
    TooLarge,
}

impl TryFrom<BigUint> for U256 {
    type Error = U256FromBigUintError;

    fn try_from(val: BigUint) -> Result<Self, Self::Error> {
        let bytes = val.to_big_endian_bytes();
        if bytes.len() > 32 {
            Err(U256FromBigUintError::TooLarge)
        } else {
            Ok(U256::from_be_slice(&bytes))
        }
    }
}

impl<'de> serde::Deserialize<'de> for BigUint {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct BigUintVisitor;

        impl<'de> de::Visitor<'de> for BigUintVisitor {
            type Value = BigUint;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("an unsigned integer string")
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(BigUint(value.parse::<NumBigUint>().map_err(|err| {
                    E::custom(format!("invalid string {}: {}", value, err))
                })?))
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(BigUint(value.parse::<NumBigUint>().map_err(|err| {
                    E::custom(format!("invalid string {}: {}", value, err))
                })?))
            }
        }

        deserializer.deserialize_any(BigUintVisitor)
    }
}

#[derive(Error, Debug)]
pub enum BigUintFromSqlError {
    #[error("Could not convert BigDecimal to BigInt")]
    ConvertBigInt,
    #[error("Could not convert BigInt to BigUint")]
    ConvertBigUint,
}

impl FromSql<Numeric, Pg> for BigUint {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        let value = <DieselBigDecimal as FromSql<Numeric, Pg>>::from_sql(bytes)?;
        let value = value
            .to_bigint()
            .ok_or(BigUintFromSqlError::ConvertBigInt)?
            .to_biguint()
            .ok_or(BigUintFromSqlError::ConvertBigUint)?;
        Ok(BigUint(value))
    }
}

#[derive(Error, Debug)]
pub enum BigUintToSqlError {
    #[error("Could not convert BigUint to BigInt")]
    ConvertBigInt,
}

impl ToSql<Numeric, Pg> for BigUint {
    fn to_sql<'b>(&'b self, out: &mut serialize::Output<'b, '_, Pg>) -> serialize::Result {
        let value =
            DieselBigDecimal::from(self.0.to_bigint().ok_or(BigUintToSqlError::ConvertBigInt)?);
        <DieselBigDecimal as ToSql<Numeric, Pg>>::to_sql(&value, &mut out.reborrow())
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_display() {
        let value_str = "1234";
        let value = value_str.parse::<BigUint>().unwrap();
        assert_eq!(format!("{:#}", value), value_str);
        assert_eq!(format!("{}", value), value_str);
    }

    #[test]
    fn test_serialize_json() {
        // zero
        let value = "0";
        let serialized = serde_json::to_string(&value.parse::<BigUint>().unwrap()).unwrap();
        assert_eq!(serialized, format!("\"{value}\""));

        // non-zero
        let value = "4";
        let serialized = serde_json::to_string(&value.parse::<BigUint>().unwrap()).unwrap();
        assert_eq!(serialized, format!("\"{value}\""));
    }

    #[test]
    fn test_deserialize_json() {
        // missing quotes
        let value = "1562";
        assert!(serde_json::from_str::<BigUint>(value).is_err_and(|err| err.is_data()));

        // zero
        let value = "0";
        let deserialized: BigUint = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<BigUint>().unwrap());

        // positive
        let value = "100";
        let deserialized: BigUint = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<BigUint>().unwrap());

        // negative
        let value = "-200";
        assert!(serde_json::from_str::<BigUint>(&format!("\"{value}\""))
            .is_err_and(|err| err.is_data()));

        // invalid characters
        let value = "foo";
        assert!(serde_json::from_str::<BigUint>(&format!("\"{value}\""))
            .is_err_and(|err| err.is_data()));
    }

    #[test]
    fn test_eq() {
        let a = "0".parse::<BigUint>().unwrap();
        let b = "0".parse::<BigUint>().unwrap();
        assert_eq!(a, b);

        let a = "0".parse::<BigUint>().unwrap();
        let b = "1".parse::<BigUint>().unwrap();
        assert_ne!(a, b);

        let a = "2".parse::<BigUint>().unwrap();
        let b = "1".parse::<BigUint>().unwrap();
        assert_ne!(a, b);

        let a = "17000".parse::<BigUint>().unwrap();
        let b = a.clone();
        assert_eq!(a, b);
    }

    #[test]
    fn test_ord() {
        let a = "0".parse::<BigUint>().unwrap();
        let b = "0".parse::<BigUint>().unwrap();
        assert!(a == b);
        assert!(a >= b);
        assert!(a <= b);
        assert!(b >= a);
        assert!(b <= a);

        let a = "10093478928347492837419802374198234"
            .parse::<BigUint>()
            .unwrap();
        let b = "8231475912834798132741982347109237419823749"
            .parse::<BigUint>()
            .unwrap();
        assert!(a < b);
        assert!(a <= b);

        let a = "1212890374081923740198234".parse::<BigUint>().unwrap();
        let b = "0".parse::<BigUint>().unwrap();
        assert!(a > b);
        assert!(a >= b);
    }

    #[test]
    fn test_add() {
        let a = "0".parse::<BigUint>().unwrap();
        let b = "0".parse::<BigUint>().unwrap();
        assert_eq!(a.clone() + b, a);

        let a = "1".parse::<BigUint>().unwrap();
        let b = "2".parse::<BigUint>().unwrap();
        assert_eq!(a + b, "3".parse::<BigUint>().unwrap());

        let mut a = "0".parse::<BigUint>().unwrap();
        let b = "0".parse::<BigUint>().unwrap();
        a += b;
        assert_eq!(a, "0".parse::<BigUint>().unwrap());

        let mut a = "1".parse::<BigUint>().unwrap();
        let b = "2".parse::<BigUint>().unwrap();
        a += b;
        assert_eq!(a, "3".parse::<BigUint>().unwrap());
    }

    #[test]
    fn test_sub() {
        let a = "0".parse::<BigUint>().unwrap();
        let b = "0".parse::<BigUint>().unwrap();
        assert_eq!(a.clone() - b, a);

        let a = "2".parse::<BigUint>().unwrap();
        let b = "1".parse::<BigUint>().unwrap();
        assert_eq!(a - b, "1".parse::<BigUint>().unwrap());

        // let a = "1".parse::<BigUint>().unwrap();
        // let b = "2".parse::<BigUint>().unwrap();
        // assert_eq!(a - b, "-3".parse::<BigUint>().unwrap());

        let mut a = "0".parse::<BigUint>().unwrap();
        let b = "0".parse::<BigUint>().unwrap();
        a -= b;
        assert_eq!(a, "0".parse::<BigUint>().unwrap());

        let mut a = "2".parse::<BigUint>().unwrap();
        let b = "1".parse::<BigUint>().unwrap();
        a -= b;
        assert_eq!(a, "1".parse::<BigUint>().unwrap());
    }

    #[test]
    #[should_panic]
    fn test_sub_negative() {
        let a = "0".parse::<BigUint>().unwrap();
        let b = "1".parse::<BigUint>().unwrap();
        let _c = a - b;
    }

    #[test]
    #[should_panic]
    fn test_sub_assign_negative() {
        let mut a = "0".parse::<BigUint>().unwrap();
        let b = "1".parse::<BigUint>().unwrap();
        a -= b;
    }

    #[test]
    fn test_mul() {
        let a = "0".parse::<BigUint>().unwrap();
        let b = "0".parse::<BigUint>().unwrap();
        assert_eq!(a * b, "0".parse::<BigUint>().unwrap());

        let a = "1".parse::<BigUint>().unwrap();
        let b = "2".parse::<BigUint>().unwrap();
        assert_eq!(a * b, "2".parse::<BigUint>().unwrap());

        let mut a = "0".parse::<BigUint>().unwrap();
        let b = "0".parse::<BigUint>().unwrap();
        a *= b;
        assert_eq!(a, "0".parse::<BigUint>().unwrap());

        let mut a = "1".parse::<BigUint>().unwrap();
        let b = "2".parse::<BigUint>().unwrap();
        a *= b;
        assert_eq!(a, "2".parse::<BigUint>().unwrap());
    }

    #[test]
    fn test_div() {
        let a = "0".parse::<BigUint>().unwrap();
        let b = "1".parse::<BigUint>().unwrap();
        assert_eq!(a / b, "0".parse::<BigUint>().unwrap());

        let a = "2".parse::<BigUint>().unwrap();
        let b = "1".parse::<BigUint>().unwrap();
        assert_eq!(a / b, "2".parse::<BigUint>().unwrap());

        let mut a = "0".parse::<BigUint>().unwrap();
        let b = "1".parse::<BigUint>().unwrap();
        a /= b;
        assert_eq!(a, "0".parse::<BigUint>().unwrap());

        let mut a = "2".parse::<BigUint>().unwrap();
        let b = "1".parse::<BigUint>().unwrap();
        a /= b;
        assert_eq!(a, "2".parse::<BigUint>().unwrap());
    }

    #[test]
    fn test_from_u256() {
        let a = "0".parse::<U256>().unwrap();
        let a: BigUint = a.into();
        assert_eq!(a, "0".parse::<BigUint>().unwrap());

        let a = "1".parse::<U256>().unwrap();
        let a: BigUint = a.into();
        assert_eq!(a, "1".parse::<BigUint>().unwrap());
    }
}
