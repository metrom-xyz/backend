use std::{fmt, sync::LazyLock};

use bigdecimal::{num_bigint::ToBigInt, BigDecimal};
use derive_more::{
    Add, AddAssign, Deref, DerefMut, Display, Div, DivAssign, FromStr, Mul, MulAssign, Neg, Rem,
    Sub, SubAssign,
};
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
    traits::{FromBytes, FromPrimitive},
};
use serde::de;
use thiserror::Error;

use super::biguint::BigUint;

pub static BI_0: LazyLock<BigInt> = LazyLock::new(|| "0".parse::<BigInt>().unwrap());
pub static BI_1: LazyLock<BigInt> = LazyLock::new(|| "1".parse::<BigInt>().unwrap());

#[derive(
    FromSqlRow,
    AsExpression,
    Deref,
    DerefMut,
    Display,
    FromStr,
    Debug,
    Clone,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Add,
    AddAssign,
    Sub,
    SubAssign,
    Mul,
    MulAssign,
    Div,
    DivAssign,
    Neg,
    Rem,
)]
#[mul(forward)]
#[mul_assign(forward)]
#[div(forward)]
#[div_assign(forward)]
#[diesel(sql_type = Numeric)]
pub struct BigInt(pub NumBigInt);

impl From<BigUint> for BigInt {
    fn from(value: BigUint) -> Self {
        BigInt(value.0.to_bigint().unwrap())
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
        assert!(serde_json::from_str::<BigInt>(value).is_err_and(|err| err.is_data()));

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
