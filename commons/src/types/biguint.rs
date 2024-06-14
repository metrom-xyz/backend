use std::{
    fmt,
    ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Sub, SubAssign},
};

use bigdecimal::BigDecimal as DieselBigDecimal;
use chrono::{DateTime, NaiveDateTime};
use derive_more::{Display, FromStr};
use diesel::{
    deserialize::{self, FromSql, FromSqlRow},
    expression::AsExpression,
    pg::{Pg, PgValue},
    serialize::{self, ToSql},
    sql_types::Numeric,
};
use num::{
    bigint::{BigUint as NumBigUint, ToBigInt},
    traits::{CheckedSub, FromPrimitive, One, ToPrimitive, Zero},
};
use serde::de;
use thiserror::Error;

use super::bigint::BigInt;

#[derive(
    FromSqlRow, Hash, AsExpression, Display, FromStr, Debug, PartialEq, Eq, PartialOrd, Ord, Clone,
)]
#[diesel(sql_type = Numeric)]
pub struct BigUint(NumBigUint);

impl BigUint {
    pub fn new(biguint: NumBigUint) -> Self {
        BigUint(biguint)
    }

    pub fn to_big_endian_bytes(&self) -> Vec<u8> {
        self.0.to_bytes_be()
    }

    pub fn unwrap(self) -> NumBigUint {
        self.0
    }
}

impl Add for BigUint {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        Self(self.0 + rhs.0)
    }
}

impl AddAssign for BigUint {
    fn add_assign(&mut self, rhs: Self) {
        self.0.add_assign(rhs.0);
    }
}

impl Mul for BigUint {
    type Output = Self;

    fn mul(self, rhs: Self) -> Self::Output {
        Self(self.0 * rhs.0)
    }
}

impl MulAssign for BigUint {
    fn mul_assign(&mut self, rhs: Self) {
        self.0.mul_assign(rhs.0);
    }
}

impl Sub<Self> for BigUint {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self::Output {
        Self(self.0 - rhs.0)
    }
}

impl CheckedSub for BigUint {
    fn checked_sub(&self, v: &Self) -> Option<Self> {
        self.0.checked_sub(&v.0).map(Self)
    }
}

impl SubAssign for BigUint {
    fn sub_assign(&mut self, rhs: Self) {
        self.0.sub_assign(rhs.0);
    }
}

impl Div for BigUint {
    type Output = Self;

    fn div(self, rhs: Self) -> Self::Output {
        Self(self.0 / rhs.0)
    }
}

impl DivAssign for BigUint {
    fn div_assign(&mut self, rhs: Self) {
        self.0.div_assign(rhs.0);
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

impl ToPrimitive for BigUint {
    fn to_f32(&self) -> Option<f32> {
        self.0.to_f32()
    }

    fn to_f64(&self) -> Option<f64> {
        self.0.to_f64()
    }

    fn to_i128(&self) -> Option<i128> {
        self.0.to_i128()
    }

    fn to_i16(&self) -> Option<i16> {
        self.0.to_i16()
    }

    fn to_i32(&self) -> Option<i32> {
        self.0.to_i32()
    }

    fn to_i64(&self) -> Option<i64> {
        self.0.to_i64()
    }

    fn to_i8(&self) -> Option<i8> {
        self.0.to_i8()
    }

    fn to_isize(&self) -> Option<isize> {
        self.0.to_isize()
    }

    fn to_u128(&self) -> Option<u128> {
        self.0.to_u128()
    }

    fn to_u16(&self) -> Option<u16> {
        self.0.to_u16()
    }

    fn to_u32(&self) -> Option<u32> {
        self.0.to_u32()
    }

    fn to_u64(&self) -> Option<u64> {
        self.0.to_u64()
    }

    fn to_u8(&self) -> Option<u8> {
        self.0.to_u8()
    }

    fn to_usize(&self) -> Option<usize> {
        self.0.to_usize()
    }
}

impl Zero for BigUint {
    fn is_zero(&self) -> bool {
        self.0.is_zero()
    }

    fn set_zero(&mut self) {
        self.0.set_zero()
    }

    fn zero() -> Self {
        Self(NumBigUint::zero())
    }
}

impl One for BigUint {
    fn is_one(&self) -> bool
    where
        Self: PartialEq,
    {
        self.0.is_one()
    }

    fn set_one(&mut self) {
        self.0.set_one()
    }

    fn one() -> Self {
        Self(NumBigUint::one())
    }
}

impl From<i64> for BigUint {
    fn from(value: i64) -> Self {
        Self(NumBigUint::from_i64(value).unwrap())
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
        let deserialized: BigUint = serde_json::from_str(value).unwrap();
        assert_eq!(deserialized, value.parse::<BigUint>().unwrap());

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
}
