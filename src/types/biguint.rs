use std::fmt::{self};

use bigdecimal::BigDecimal;
use derive_more::{Add, AddAssign, Deref, Display, Div, FromStr, Mul, MulAssign, Sub};
use diesel::{
    deserialize::{self, FromSql, FromSqlRow},
    expression::AsExpression,
    pg::{Pg, PgValue},
    serialize::{self, ToSql},
    sql_types::Numeric,
};
use num_bigint::{BigUint as NumBigUint, ToBigInt};
use num_traits::{FromPrimitive, Zero};
use serde::de;
use thiserror::Error;

use super::bigint::BigInt;

#[derive(
    FromSqlRow,
    AsExpression,
    Deref,
    Display,
    FromStr,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Clone,
    Add,
    Sub,
    Mul,
    Div,
    AddAssign,
    MulAssign,
)]
#[mul(forward)]
#[div(forward)]
#[diesel(sql_type = Numeric)]
pub struct BigUint(pub NumBigUint);

impl BigUint {
    pub fn zero() -> Self {
        BigUint(NumBigUint::zero())
    }
}

impl BigUint {
    #[inline]
    pub fn to_bigint(&self) -> BigInt {
        // to_bigint never returns none
        BigInt(self.0.to_bigint().unwrap())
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

            fn visit_i8<E>(self, value: i8) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigUint(
                    NumBigUint::from_i8(value)
                        .ok_or(E::custom(format!("invalid i8: {}", value)))?,
                ))
            }

            fn visit_i16<E>(self, value: i16) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigUint(
                    NumBigUint::from_i16(value)
                        .ok_or(E::custom(format!("invalid i16: {}", value)))?,
                ))
            }

            fn visit_i32<E>(self, value: i32) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigUint(
                    NumBigUint::from_i32(value)
                        .ok_or(E::custom(format!("invalid i32: {}", value)))?,
                ))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigUint(
                    NumBigUint::from_i64(value)
                        .ok_or(E::custom(format!("invalid i64: {}", value)))?,
                ))
            }

            fn visit_i128<E>(self, value: i128) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigUint(
                    NumBigUint::from_i128(value)
                        .ok_or(E::custom(format!("invalid i128: {}", value)))?,
                ))
            }

            fn visit_u8<E>(self, value: u8) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigUint(
                    NumBigUint::from_u8(value)
                        .ok_or(E::custom(format!("invalid u8: {}", value)))?,
                ))
            }

            fn visit_u16<E>(self, value: u16) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigUint(
                    NumBigUint::from_u16(value)
                        .ok_or(E::custom(format!("invalid u16: {}", value)))?,
                ))
            }

            fn visit_u32<E>(self, value: u32) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigUint(
                    NumBigUint::from_u32(value)
                        .ok_or(E::custom(format!("invalid u32: {}", value)))?,
                ))
            }

            fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigUint(
                    NumBigUint::from_u64(value)
                        .ok_or(E::custom(format!("invalid u64: {}", value)))?,
                ))
            }

            fn visit_u128<E>(self, value: u128) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(BigUint(
                    NumBigUint::from_u128(value)
                        .ok_or(E::custom(format!("invalid u128: {}", value)))?,
                ))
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
    #[error("Could not convert value to BigInt")]
    ConvertBigInt,
    #[error("Could not convert BigInt value to BigUnt")]
    ConvertBigUint,
}

impl FromSql<Numeric, Pg> for BigUint {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        let value = <BigDecimal as FromSql<Numeric, Pg>>::from_sql(bytes)?;
        let value = value
            .to_bigint()
            .ok_or(BigUintFromSqlError::ConvertBigInt)?
            .to_biguint()
            .ok_or(BigUintFromSqlError::ConvertBigUint)?;
        Ok(BigUint(value))
    }
}

impl ToSql<Numeric, Pg> for BigUint {
    fn to_sql<'b>(&'b self, out: &mut serialize::Output<'b, '_, Pg>) -> serialize::Result {
        let value = BigDecimal::new(
            self.0
                .to_bigint()
                .ok_or(BigUintFromSqlError::ConvertBigInt)?,
            0,
        );
        <BigDecimal as ToSql<Numeric, Pg>>::to_sql(&value, &mut out.reborrow())
    }
}
