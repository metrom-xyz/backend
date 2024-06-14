use std::{
    fmt,
    ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Rem, Sub, SubAssign},
};

use bigdecimal::{num_bigint::ToBigInt, BigDecimal};
use derive_more::{Deref, Display, FromStr};
use diesel::{
    deserialize::{self, FromSql, FromSqlRow},
    expression::AsExpression,
    pg::{Pg, PgValue},
    serialize::{self, ToSql},
    sql_types::Numeric,
};
use ethers::types::U256;
use num::{
    bigint::BigInt as NumBigInt,
    traits::{FromBytes, FromPrimitive, Num, One, Signed, Zero},
};
use serde::de;
use thiserror::Error;

use super::biguint::BigUint;

#[derive(
    FromSqlRow, AsExpression, Deref, Display, FromStr, Debug, Clone, PartialEq, Eq, PartialOrd, Ord,
)]
#[diesel(sql_type = Numeric)]
pub struct BigInt(NumBigInt);

impl BigInt {
    pub fn unwrap(self) -> NumBigInt {
        self.0
    }
}

impl Add for BigInt {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        Self(self.0 + rhs.0)
    }
}

impl AddAssign for BigInt {
    fn add_assign(&mut self, rhs: Self) {
        self.0.add_assign(rhs.0);
    }
}

impl Mul for BigInt {
    type Output = Self;

    fn mul(self, rhs: Self) -> Self::Output {
        Self(self.0 * rhs.0)
    }
}

impl MulAssign for BigInt {
    fn mul_assign(&mut self, rhs: Self) {
        self.0.mul_assign(rhs.0);
    }
}

impl Sub for BigInt {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self::Output {
        Self(self.0 - rhs.0)
    }
}

impl SubAssign for BigInt {
    fn sub_assign(&mut self, rhs: Self) {
        self.0.sub_assign(rhs.0);
    }
}

impl Div for BigInt {
    type Output = Self;

    fn div(self, rhs: Self) -> Self::Output {
        Self(self.0 / rhs.0)
    }
}

impl Neg for BigInt {
    type Output = BigInt;

    fn neg(self) -> Self::Output {
        Self(self.0.neg())
    }
}

impl Rem for BigInt {
    type Output = BigInt;

    fn rem(self, rhs: Self) -> Self::Output {
        Self(self.0.rem(rhs.0))
    }
}

impl Zero for BigInt {
    fn is_zero(&self) -> bool {
        self.0.is_zero()
    }

    fn set_zero(&mut self) {
        self.0.set_zero()
    }

    fn zero() -> Self {
        Self(NumBigInt::zero())
    }
}

impl One for BigInt {
    fn is_one(&self) -> bool
    where
        Self: PartialEq,
    {
        self.0.is_one()
    }

    fn one() -> Self {
        Self(NumBigInt::one())
    }

    fn set_one(&mut self) {
        self.0.set_one()
    }
}

impl Num for BigInt {
    type FromStrRadixErr = num::bigint::ParseBigIntError;

    fn from_str_radix(str: &str, radix: u32) -> Result<Self, Self::FromStrRadixErr> {
        let parsed = NumBigInt::from_str_radix(str, radix)?;
        Ok(Self(parsed))
    }
}

impl Signed for BigInt {
    fn abs(&self) -> Self {
        Self(self.0.abs())
    }

    fn abs_sub(&self, other: &Self) -> Self {
        Self(self.0.abs_sub(&other.0))
    }

    fn is_negative(&self) -> bool {
        self.0.is_negative()
    }

    fn is_positive(&self) -> bool {
        self.0.is_positive()
    }

    fn signum(&self) -> Self {
        Self(self.0.signum())
    }
}

impl DivAssign for BigInt {
    fn div_assign(&mut self, rhs: Self) {
        self.0.div_assign(rhs.0);
    }
}

impl From<BigUint> for BigInt {
    fn from(value: BigUint) -> Self {
        BigInt(value.unwrap().to_bigint().unwrap())
    }
}

impl From<U256> for BigInt {
    fn from(value: U256) -> Self {
        let mut bytes = [0u8; 32];
        value.to_big_endian(&mut bytes);
        Self(NumBigInt::from_be_bytes(&bytes))
    }
}

impl From<i64> for BigInt {
    fn from(value: i64) -> Self {
        Self(NumBigInt::from_i64(value).unwrap())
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
    #[error("Could not convert BigDecimal to BigInt")]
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

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_display() {
        let value_str = "-1234";
        let value = value_str.parse::<BigInt>().unwrap();
        assert_eq!(format!("{:#}", value), value_str);
        assert_eq!(format!("{}", value), value_str);
    }

    #[test]
    fn test_serialize_json() {
        // zero
        let value = "0";
        let serialized = serde_json::to_string(&value.parse::<BigInt>().unwrap()).unwrap();
        assert_eq!(serialized, format!("\"{value}\""));

        // positive
        let value = "4";
        let serialized = serde_json::to_string(&value.parse::<BigInt>().unwrap()).unwrap();
        assert_eq!(serialized, format!("\"{value}\""));

        // negative
        let value = "-12345";
        let serialized = serde_json::to_string(&value.parse::<BigInt>().unwrap()).unwrap();
        assert_eq!(serialized, format!("\"{value}\""));
    }

    #[test]
    fn test_deserialize_json() {
        // missing quotes
        let value = "1562";
        let deserialized: BigInt = serde_json::from_str(value).unwrap();
        assert_eq!(deserialized, value.parse::<BigInt>().unwrap());

        // zero
        let value = "0";
        let deserialized: BigInt = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<BigInt>().unwrap());

        // positive
        let value = "100";
        let deserialized: BigInt = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<BigInt>().unwrap());

        // negative
        let value = "-200";
        let deserialized: BigInt = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<BigInt>().unwrap());

        // invalid characters
        let value = "foo";
        assert!(
            serde_json::from_str::<BigInt>(&format!("\"{value}\"")).is_err_and(|err| err.is_data())
        );
    }

    #[test]
    fn test_eq() {
        let a = "0".parse::<BigInt>().unwrap();
        let b = "0".parse::<BigInt>().unwrap();
        assert_eq!(a, b);

        let a = "-1".parse::<BigInt>().unwrap();
        let b = "1".parse::<BigInt>().unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn test_ord() {
        let a = "0".parse::<BigInt>().unwrap();
        let b = "0".parse::<BigInt>().unwrap();
        assert!(a == b);
        assert!(a >= b);
        assert!(a <= b);
        assert!(b >= a);
        assert!(b <= a);

        let a = "10093478928347492837419802374198234"
            .parse::<BigInt>()
            .unwrap();
        let b = "8231475912834798132741982347109237419823749"
            .parse::<BigInt>()
            .unwrap();
        assert!(a < b);
        assert!(a <= b);

        let a = "-2341234".parse::<BigInt>().unwrap();
        let b = "-1212890374081923740198234".parse::<BigInt>().unwrap();
        assert!(a > b);
        assert!(a >= b);
    }

    #[test]
    fn test_add() {
        let a = "0".parse::<BigInt>().unwrap();
        let b = "0".parse::<BigInt>().unwrap();
        assert_eq!(a.clone() + b, a);

        let a = "1".parse::<BigInt>().unwrap();
        let b = "2".parse::<BigInt>().unwrap();
        assert_eq!(a + b, "3".parse::<BigInt>().unwrap());

        let a = "-1".parse::<BigInt>().unwrap();
        let b = "2".parse::<BigInt>().unwrap();
        assert_eq!(a + b, "1".parse::<BigInt>().unwrap());

        let a = "-1".parse::<BigInt>().unwrap();
        let b = "-3".parse::<BigInt>().unwrap();
        assert_eq!(a + b, "-4".parse::<BigInt>().unwrap());

        let mut a = "0".parse::<BigInt>().unwrap();
        let b = "0".parse::<BigInt>().unwrap();
        a += b;
        assert_eq!(a, "0".parse::<BigInt>().unwrap());

        let mut a = "1".parse::<BigInt>().unwrap();
        let b = "2".parse::<BigInt>().unwrap();
        a += b;
        assert_eq!(a, "3".parse::<BigInt>().unwrap());

        let mut a = "-1".parse::<BigInt>().unwrap();
        let b = "2".parse::<BigInt>().unwrap();
        a += b;
        assert_eq!(a, "1".parse::<BigInt>().unwrap());

        let mut a = "-1".parse::<BigInt>().unwrap();
        let b = "-3".parse::<BigInt>().unwrap();
        a += b;
        assert_eq!(a, "-4".parse::<BigInt>().unwrap());
    }

    #[test]
    fn test_sub() {
        let a = "0".parse::<BigInt>().unwrap();
        let b = "0".parse::<BigInt>().unwrap();
        assert_eq!(a.clone() - b, a);

        let a = "1".parse::<BigInt>().unwrap();
        let b = "2".parse::<BigInt>().unwrap();
        assert_eq!(a - b, "-1".parse::<BigInt>().unwrap());

        let a = "-1".parse::<BigInt>().unwrap();
        let b = "2".parse::<BigInt>().unwrap();
        assert_eq!(a - b, "-3".parse::<BigInt>().unwrap());

        let a = "-1".parse::<BigInt>().unwrap();
        let b = "-3".parse::<BigInt>().unwrap();
        assert_eq!(a - b, "2".parse::<BigInt>().unwrap());

        let mut a = "0".parse::<BigInt>().unwrap();
        let b = "0".parse::<BigInt>().unwrap();
        a -= b;
        assert_eq!(a, "0".parse::<BigInt>().unwrap());

        let mut a = "1".parse::<BigInt>().unwrap();
        let b = "2".parse::<BigInt>().unwrap();
        a -= b;
        assert_eq!(a, "-1".parse::<BigInt>().unwrap());

        let mut a = "-1".parse::<BigInt>().unwrap();
        let b = "2".parse::<BigInt>().unwrap();
        a -= b;
        assert_eq!(a, "-3".parse::<BigInt>().unwrap());

        let mut a = "-1".parse::<BigInt>().unwrap();
        let b = "-3".parse::<BigInt>().unwrap();
        a -= b;
        assert_eq!(a, "2".parse::<BigInt>().unwrap());
    }

    #[test]
    fn test_mul() {
        let a = "0".parse::<BigInt>().unwrap();
        let b = "0".parse::<BigInt>().unwrap();
        assert_eq!(a * b, "0".parse::<BigInt>().unwrap());

        let a = "1".parse::<BigInt>().unwrap();
        let b = "2".parse::<BigInt>().unwrap();
        assert_eq!(a * b, "2".parse::<BigInt>().unwrap());

        let a = "-1".parse::<BigInt>().unwrap();
        let b = "2".parse::<BigInt>().unwrap();
        assert_eq!(a * b, "-2".parse::<BigInt>().unwrap());

        let a = "-1".parse::<BigInt>().unwrap();
        let b = "-3".parse::<BigInt>().unwrap();
        assert_eq!(a * b, "3".parse::<BigInt>().unwrap());

        let mut a = "0".parse::<BigInt>().unwrap();
        let b = "0".parse::<BigInt>().unwrap();
        a *= b;
        assert_eq!(a, "0".parse::<BigInt>().unwrap());

        let mut a = "1".parse::<BigInt>().unwrap();
        let b = "2".parse::<BigInt>().unwrap();
        a *= b;
        assert_eq!(a, "2".parse::<BigInt>().unwrap());

        let mut a = "-1".parse::<BigInt>().unwrap();
        let b = "2".parse::<BigInt>().unwrap();
        a *= b;
        assert_eq!(a, "-2".parse::<BigInt>().unwrap());

        let mut a = "-1".parse::<BigInt>().unwrap();
        let b = "-3".parse::<BigInt>().unwrap();
        a *= b;
        assert_eq!(a, "3".parse::<BigInt>().unwrap());
    }

    #[test]
    fn test_div() {
        let a = "0".parse::<BigInt>().unwrap();
        let b = "1".parse::<BigInt>().unwrap();
        assert_eq!(a.clone() / b, a);

        let a = "2".parse::<BigInt>().unwrap();
        let b = "1".parse::<BigInt>().unwrap();
        assert_eq!(a / b, "2".parse::<BigInt>().unwrap());

        let a = "-4".parse::<BigInt>().unwrap();
        let b = "2".parse::<BigInt>().unwrap();
        assert_eq!(a / b, "-2".parse::<BigInt>().unwrap());

        let a = "-6".parse::<BigInt>().unwrap();
        let b = "-3".parse::<BigInt>().unwrap();
        assert_eq!(a / b, "2".parse::<BigInt>().unwrap());

        let mut a = "0".parse::<BigInt>().unwrap();
        let b = "1".parse::<BigInt>().unwrap();
        a /= b;
        assert_eq!(a, "0".parse::<BigInt>().unwrap());

        let mut a = "2".parse::<BigInt>().unwrap();
        let b = "1".parse::<BigInt>().unwrap();
        a /= b;
        assert_eq!(a, "2".parse::<BigInt>().unwrap());

        let mut a = "-4".parse::<BigInt>().unwrap();
        let b = "2".parse::<BigInt>().unwrap();
        a /= b;
        assert_eq!(a, "-2".parse::<BigInt>().unwrap());

        let mut a = "-6".parse::<BigInt>().unwrap();
        let b = "-3".parse::<BigInt>().unwrap();
        a /= b;
        assert_eq!(a, "2".parse::<BigInt>().unwrap());
    }

    #[test]
    fn test_from_u256() {
        let a = "0".parse::<U256>().unwrap();
        let a: BigInt = a.into();
        assert_eq!(a, "0".parse::<BigInt>().unwrap());

        let a = "1".parse::<U256>().unwrap();
        let a: BigInt = a.into();
        assert_eq!(a, "1".parse::<BigInt>().unwrap());
    }
}
