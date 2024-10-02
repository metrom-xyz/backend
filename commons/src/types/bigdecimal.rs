use std::{
    fmt::{Debug, Display, Formatter},
    sync::LazyLock,
};

use alloy::primitives::U256;
use bigdecimal::{BigDecimal as InnerBigDecimal, FromPrimitive, One, Zero};
use derive_more::{Add, AddAssign, Deref, DerefMut, Div, FromStr, Mul, MulAssign, Sub, SubAssign};
use diesel::{
    deserialize::{self, FromSql, FromSqlRow},
    expression::AsExpression,
    pg::{Pg, PgValue},
    serialize::{self, ToSql},
    sql_types::Numeric,
};
use num::{bigint::ToBigInt, pow::Pow};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::{BigInt, BigUint};

pub use bigdecimal::ParseBigDecimalError;

pub static BD_0: LazyLock<BigDecimal> = LazyLock::new(|| "0".parse::<BigDecimal>().unwrap());
pub static BD_1: LazyLock<BigDecimal> = LazyLock::new(|| "1".parse::<BigDecimal>().unwrap());

#[derive(
    AsExpression,
    FromStr,
    FromSqlRow,
    Clone,
    PartialEq,
    Deref,
    DerefMut,
    Eq,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    Add,
    AddAssign,
    Sub,
    SubAssign,
    Mul,
    MulAssign,
    Div,
)]
#[mul(forward)]
#[mul_assign(forward)]
#[div(forward)]
#[diesel(sql_type = Numeric)]
pub struct BigDecimal(pub InnerBigDecimal);

impl BigDecimal {
    pub fn with_scale(&self, new_scale: i64) -> Self {
        Self(self.0.with_scale(new_scale))
    }
}

impl Display for BigDecimal {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Debug for BigDecimal {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Pow<u32> for BigDecimal {
    type Output = BigDecimal;

    fn pow(self, rhs: u32) -> Self::Output {
        if self.0.is_zero() {
            Self(InnerBigDecimal::zero())
        } else if self.0.is_one() || rhs == 0 {
            Self(InnerBigDecimal::one())
        } else {
            let mut out = self.clone();
            for _ in 1..rhs {
                out *= self.clone();
            }
            out
        }
    }
}

impl From<i64> for BigDecimal {
    fn from(value: i64) -> Self {
        Self(InnerBigDecimal::from_i64(value).unwrap())
    }
}

impl From<f64> for BigDecimal {
    fn from(value: f64) -> Self {
        Self(InnerBigDecimal::from_f64(value).unwrap())
    }
}

impl From<BigUint> for BigDecimal {
    fn from(value: BigUint) -> Self {
        Self(InnerBigDecimal::from(value.0.to_bigint().unwrap()))
    }
}

impl From<U256> for BigDecimal {
    fn from(value: U256) -> Self {
        let bigint: BigInt = value.into();
        Self(InnerBigDecimal::from(bigint.0))
    }
}

#[derive(Error, Debug)]
pub enum BigUintFromBigDecimalError {
    #[error("{0} cannot be converted to a BigUint")]
    Invalid(BigDecimal),
    #[error("{0} is negative")]
    Negative(BigDecimal),
}

impl TryInto<BigUint> for BigDecimal {
    type Error = BigUintFromBigDecimalError;

    fn try_into(self) -> Result<BigUint, Self::Error> {
        self.clone()
            .to_bigint()
            .ok_or(BigUintFromBigDecimalError::Invalid(self.clone()))?
            .to_biguint()
            .map(BigUint)
            .ok_or(BigUintFromBigDecimalError::Negative(self))
    }
}

impl FromSql<Numeric, Pg> for BigDecimal {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        Ok(BigDecimal(
            <InnerBigDecimal as FromSql<Numeric, Pg>>::from_sql(bytes)?,
        ))
    }
}

impl ToSql<Numeric, Pg> for BigDecimal {
    fn to_sql<'b>(&'b self, out: &mut serialize::Output<'b, '_, Pg>) -> serialize::Result {
        <InnerBigDecimal as ToSql<Numeric, Pg>>::to_sql(&self.0, &mut out.reborrow())
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_display() {
        let value_str = "1234.1";
        let value = value_str.parse::<BigDecimal>().unwrap();
        assert_eq!(format!("{:#}", value), value_str);
        assert_eq!(format!("{}", value), value_str);
    }

    #[test]
    fn test_serialize_json() {
        // zero
        let value = "0";
        let serialized = serde_json::to_string(&value.parse::<BigDecimal>().unwrap()).unwrap();
        assert_eq!(serialized, format!("\"{value}\""));

        // non-zero int
        let value = "190";
        let serialized = serde_json::to_string(&value.parse::<BigDecimal>().unwrap()).unwrap();
        assert_eq!(serialized, format!("\"{value}\""));

        // non-zero
        let value = "4.111";
        let serialized = serde_json::to_string(&value.parse::<BigDecimal>().unwrap()).unwrap();
        assert_eq!(serialized, format!("\"{value}\""));
    }

    #[test]
    fn test_deserialize_json() {
        // missing quotes int
        let value = "1562";
        let deserialized: BigDecimal = serde_json::from_str(value).unwrap();
        assert_eq!(deserialized, value.parse::<BigDecimal>().unwrap());

        // missing quotes
        let value = "1562.19";
        let deserialized: BigDecimal = serde_json::from_str(value).unwrap();
        assert_eq!(
            deserialized.with_scale(2),
            value.parse::<BigDecimal>().unwrap().with_scale(2)
        );

        // zero
        let value = "0";
        let deserialized: BigDecimal = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<BigDecimal>().unwrap());

        // positive int
        let value = "100";
        let deserialized: BigDecimal = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<BigDecimal>().unwrap());

        // positive
        let value = "100.195634";
        let deserialized: BigDecimal = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<BigDecimal>().unwrap());

        // negative int
        let value = "-1700";
        let deserialized: BigDecimal = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<BigDecimal>().unwrap());

        // negative
        let value = "-200.195634";
        let deserialized: BigDecimal = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<BigDecimal>().unwrap());

        // invalid characters
        let value = "foo";
        assert!(serde_json::from_str::<BigDecimal>(&format!("\"{value}\""))
            .is_err_and(|err| err.is_data()));
    }

    #[test]
    fn test_eq() {
        let a = "0".parse::<BigDecimal>().unwrap();
        let b = "0".parse::<BigDecimal>().unwrap();
        assert_eq!(a, b);

        let a = "0.12".parse::<BigDecimal>().unwrap();
        let b = "0.12".parse::<BigDecimal>().unwrap();
        assert_eq!(a, b);

        let a = "0".parse::<BigDecimal>().unwrap();
        let b = "1".parse::<BigDecimal>().unwrap();
        assert_ne!(a, b);

        let a = "0.19".parse::<BigDecimal>().unwrap();
        let b = "1.19".parse::<BigDecimal>().unwrap();
        assert_ne!(a, b);

        let a = "19.18".parse::<BigDecimal>().unwrap();
        let b = "19.179999999".parse::<BigDecimal>().unwrap();
        assert_ne!(a, b);

        let a = "17000".parse::<BigDecimal>().unwrap();
        let b = a.clone();
        assert_eq!(a, b);
    }

    #[test]
    fn test_ord() {
        let a = "0".parse::<BigDecimal>().unwrap();
        let b = "0".parse::<BigDecimal>().unwrap();
        assert!(a == b);
        assert!(a >= b);
        assert!(a <= b);
        assert!(b >= a);
        assert!(b <= a);

        let a = "0.19027661".parse::<BigDecimal>().unwrap();
        let b = "0.19027661".parse::<BigDecimal>().unwrap();
        assert!(a == b);
        assert!(a >= b);
        assert!(a <= b);
        assert!(b >= a);
        assert!(b <= a);

        let a = "10093478928347492837419802374198234"
            .parse::<BigDecimal>()
            .unwrap();
        let b = "8231475912834798132741982347109237419823749"
            .parse::<BigDecimal>()
            .unwrap();
        assert!(a < b);
        assert!(a <= b);

        let a = "10093478928347492837419802374198234.1991"
            .parse::<BigDecimal>()
            .unwrap();
        let b = "8231475912834798132741982347109237419823749.1991"
            .parse::<BigDecimal>()
            .unwrap();
        assert!(a < b);
        assert!(a <= b);

        let a = "1212890374081923740198234".parse::<BigDecimal>().unwrap();
        let b = "0".parse::<BigDecimal>().unwrap();
        assert!(a > b);
        assert!(a >= b);

        let a = "1212890374081923740198234.99"
            .parse::<BigDecimal>()
            .unwrap();
        let b = "0.99".parse::<BigDecimal>().unwrap();
        assert!(a > b);
        assert!(a >= b);
    }

    #[test]
    fn test_add() {
        let a = "0".parse::<BigDecimal>().unwrap();
        let b = "0".parse::<BigDecimal>().unwrap();
        assert_eq!(a.clone() + b, a);

        let a = "0.19".parse::<BigDecimal>().unwrap();
        let b = "0.19".parse::<BigDecimal>().unwrap();
        assert_eq!(a + b, "0.38".parse::<BigDecimal>().unwrap());

        let a = "1".parse::<BigDecimal>().unwrap();
        let b = "2".parse::<BigDecimal>().unwrap();
        assert_eq!(a + b, "3".parse::<BigDecimal>().unwrap());

        let a = "1.77".parse::<BigDecimal>().unwrap();
        let b = "2.77".parse::<BigDecimal>().unwrap();
        assert_eq!(a + b, "4.54".parse::<BigDecimal>().unwrap());

        let mut a = "0".parse::<BigDecimal>().unwrap();
        let b = "0".parse::<BigDecimal>().unwrap();
        a += b;
        assert_eq!(a, "0".parse::<BigDecimal>().unwrap());

        let mut a = "0.40".parse::<BigDecimal>().unwrap();
        let b = "0.30".parse::<BigDecimal>().unwrap();
        a += b;
        assert_eq!(a, "0.70".parse::<BigDecimal>().unwrap());

        let mut a = "1".parse::<BigDecimal>().unwrap();
        let b = "2".parse::<BigDecimal>().unwrap();
        a += b;
        assert_eq!(a, "3".parse::<BigDecimal>().unwrap());

        let mut a = "1.90".parse::<BigDecimal>().unwrap();
        let b = "2.10".parse::<BigDecimal>().unwrap();
        a += b;
        assert_eq!(a, "4".parse::<BigDecimal>().unwrap());
    }

    #[test]
    fn test_sub() {
        let a = "0".parse::<BigDecimal>().unwrap();
        let b = "0".parse::<BigDecimal>().unwrap();
        assert_eq!(a.clone() - b, a);

        let a = "0.20".parse::<BigDecimal>().unwrap();
        let b = "0.50".parse::<BigDecimal>().unwrap();
        assert_eq!(a.clone() - b, "-0.30".parse::<BigDecimal>().unwrap());

        let a = "2".parse::<BigDecimal>().unwrap();
        let b = "1".parse::<BigDecimal>().unwrap();
        assert_eq!(a - b, "1".parse::<BigDecimal>().unwrap());

        let a = "2.20".parse::<BigDecimal>().unwrap();
        let b = "1.15".parse::<BigDecimal>().unwrap();
        assert_eq!(a - b, "1.05".parse::<BigDecimal>().unwrap());

        let mut a = "0".parse::<BigDecimal>().unwrap();
        let b = "0".parse::<BigDecimal>().unwrap();
        a -= b;
        assert_eq!(a, "0".parse::<BigDecimal>().unwrap());

        let mut a = "0.20".parse::<BigDecimal>().unwrap();
        let b = "0.50".parse::<BigDecimal>().unwrap();
        a -= b;
        assert_eq!(a, "-0.30".parse::<BigDecimal>().unwrap());

        let mut a = "2".parse::<BigDecimal>().unwrap();
        let b = "1".parse::<BigDecimal>().unwrap();
        a -= b;
        assert_eq!(a, "1".parse::<BigDecimal>().unwrap());

        let mut a = "2.20".parse::<BigDecimal>().unwrap();
        let b = "1.15".parse::<BigDecimal>().unwrap();
        a -= b;
        assert_eq!(a, "1.05".parse::<BigDecimal>().unwrap());
    }

    #[test]
    fn test_mul() {
        let a = "0".parse::<BigDecimal>().unwrap();
        let b = "0".parse::<BigDecimal>().unwrap();
        assert_eq!(a * b, "0".parse::<BigDecimal>().unwrap());

        let a = "0.20".parse::<BigDecimal>().unwrap();
        let b = "0.40".parse::<BigDecimal>().unwrap();
        assert_eq!(a * b, "0.08".parse::<BigDecimal>().unwrap());

        let a = "1".parse::<BigDecimal>().unwrap();
        let b = "2".parse::<BigDecimal>().unwrap();
        assert_eq!(a * b, "2".parse::<BigDecimal>().unwrap());

        let a = "1.90".parse::<BigDecimal>().unwrap();
        let b = "2.1789".parse::<BigDecimal>().unwrap();
        assert_eq!(a * b, "4.13991".parse::<BigDecimal>().unwrap());

        let mut a = "0".parse::<BigDecimal>().unwrap();
        let b = "0".parse::<BigDecimal>().unwrap();
        a *= b;
        assert_eq!(a, "0".parse::<BigDecimal>().unwrap());

        let mut a = "0.20".parse::<BigDecimal>().unwrap();
        let b = "0.40".parse::<BigDecimal>().unwrap();
        a *= b;
        assert_eq!(a, "0.08".parse::<BigDecimal>().unwrap());

        let mut a = "1".parse::<BigDecimal>().unwrap();
        let b = "2".parse::<BigDecimal>().unwrap();
        a *= b;
        assert_eq!(a, "2".parse::<BigDecimal>().unwrap());

        let mut a = "1.90".parse::<BigDecimal>().unwrap();
        let b = "2.1789".parse::<BigDecimal>().unwrap();
        a *= b;
        assert_eq!(a, "4.13991".parse::<BigDecimal>().unwrap());
    }

    #[test]
    fn test_div() {
        let a = "0".parse::<BigDecimal>().unwrap();
        let b = "1".parse::<BigDecimal>().unwrap();
        assert_eq!(a / b, "0".parse::<BigDecimal>().unwrap());

        let a = "0.90".parse::<BigDecimal>().unwrap().with_scale(2);
        let b = "1.00000001".parse::<BigDecimal>().unwrap().with_scale(8);
        assert_eq!(
            (a / b).with_scale(9),
            "0.899999991".parse::<BigDecimal>().unwrap().with_scale(9)
        );

        let a = "2.190".parse::<BigDecimal>().unwrap().with_scale(3);
        let b = "1.091".parse::<BigDecimal>().unwrap().with_scale(3);
        assert_eq!(
            (a / b).with_scale(11),
            "2.00733272227"
                .parse::<BigDecimal>()
                .unwrap()
                .with_scale(11)
        );
    }

    #[test]
    fn test_zero() {
        assert_eq!(*BD_0, "0".parse::<BigDecimal>().unwrap());
    }

    #[test]
    fn test_pow_u32() {
        let value = "2".parse::<BigDecimal>().unwrap();
        let value = value.pow(0);
        assert!(value.is_one());

        let value = "2".parse::<BigDecimal>().unwrap();
        let value = value.pow(1);
        assert_eq!(value, "2".parse::<BigDecimal>().unwrap());

        let value = "0".parse::<BigDecimal>().unwrap();
        let value = value.pow(100029);
        assert!(value.is_zero());

        let value = "1".parse::<BigDecimal>().unwrap();
        let value = value.pow(10);
        assert!(value.is_one());

        let value = "2".parse::<BigDecimal>().unwrap();
        let value = value.pow(10);
        assert_eq!(value, "1024".parse::<BigDecimal>().unwrap());
    }
}
