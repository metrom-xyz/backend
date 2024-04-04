use std::fmt;

use bigdecimal::BigDecimal;
use derive_more::{Add, AddAssign, Deref, Display, Div, FromStr, Mul, MulAssign, Sub};
use diesel::{
    deserialize::{self, FromSql, FromSqlRow},
    expression::AsExpression,
    pg::{Pg, PgValue},
    serialize::{self, ToSql},
    sql_types::Numeric,
};
use num_bigint::{BigInt as NumBigInt, ToBigInt};
use num_traits::FromPrimitive;
use serde::de;
use thiserror::Error;

use super::biguint::BigUint;

#[derive(
    FromSqlRow,
    AsExpression,
    Deref,
    Display,
    FromStr,
    Debug,
    PartialEq,
    Clone,
    Add,
    Sub,
    Mul,
    Div,
    AddAssign,
    MulAssign,
)]
#[diesel(sql_type = Numeric)]
pub struct BigInt(pub NumBigInt);

impl BigInt {
    #[inline]
    pub fn to_biguint(&self) -> Option<BigUint> {
        self.0.to_biguint().map(|bu| BigUint(bu))
    }
}

impl<'de> serde::Deserialize<'de> for BigInt {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct BigIntVisitor;

        impl<'de> de::Visitor<'de> for BigIntVisitor {
            type Value = BigInt;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("an integer string")
            }

            fn visit_i8<E>(self, value: i8) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigInt(
                    NumBigInt::from_i8(value).ok_or(E::custom(format!("invalid i8: {}", value)))?,
                ))
            }

            fn visit_i16<E>(self, value: i16) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigInt(
                    NumBigInt::from_i16(value)
                        .ok_or(E::custom(format!("invalid i16: {}", value)))?,
                ))
            }

            fn visit_i32<E>(self, value: i32) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigInt(
                    NumBigInt::from_i32(value)
                        .ok_or(E::custom(format!("invalid i32: {}", value)))?,
                ))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigInt(
                    NumBigInt::from_i64(value)
                        .ok_or(E::custom(format!("invalid i64: {}", value)))?,
                ))
            }

            fn visit_i128<E>(self, value: i128) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigInt(
                    NumBigInt::from_i128(value)
                        .ok_or(E::custom(format!("invalid i128: {}", value)))?,
                ))
            }

            fn visit_u8<E>(self, value: u8) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigInt(
                    NumBigInt::from_u8(value).ok_or(E::custom(format!("invalid u8: {}", value)))?,
                ))
            }

            fn visit_u16<E>(self, value: u16) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigInt(
                    NumBigInt::from_u16(value)
                        .ok_or(E::custom(format!("invalid u16: {}", value)))?,
                ))
            }

            fn visit_u32<E>(self, value: u32) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigInt(
                    NumBigInt::from_u32(value)
                        .ok_or(E::custom(format!("invalid u32: {}", value)))?,
                ))
            }

            fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigInt(
                    NumBigInt::from_u64(value)
                        .ok_or(E::custom(format!("invalid u64: {}", value)))?,
                ))
            }

            fn visit_u128<E>(self, value: u128) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigInt(
                    NumBigInt::from_u128(value)
                        .ok_or(E::custom(format!("invalid u128: {}", value)))?,
                ))
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(BigInt(value.parse::<NumBigInt>().map_err(|err| {
                    E::custom(format!("invalid string {}: {}", value, err))
                })?))
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(BigInt(value.parse::<NumBigInt>().map_err(|err| {
                    E::custom(format!("invalid string {}: {}", value, err))
                })?))
            }
        }

        deserializer.deserialize_any(BigIntVisitor)
    }
}

impl serde::Serialize for BigInt {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.0.to_string())
    }
}

#[derive(Error, Debug)]
pub enum BigIntFromSqlError {
    #[error("Could not convert value to BigInt")]
    ConvertBigInt,
}

impl FromSql<Numeric, Pg> for BigInt {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        let value = <BigDecimal as FromSql<Numeric, Pg>>::from_sql(bytes)?;
        let value = value.to_bigint().ok_or(BigIntFromSqlError::ConvertBigInt)?;
        Ok(BigInt(value))
    }
}

impl ToSql<Numeric, Pg> for BigInt {
    fn to_sql<'b>(&'b self, out: &mut serialize::Output<'b, '_, Pg>) -> serialize::Result {
        let value = BigDecimal::new(self.0.clone(), 0);
        <BigDecimal as ToSql<Numeric, Pg>>::to_sql(&value, &mut out.reborrow())
    }
}
