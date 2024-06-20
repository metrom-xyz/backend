use bigdecimal::{BigDecimal as InnerBigDecimal, FromPrimitive, One, Zero};
use derive_more::{
    Add, AddAssign, Deref, DerefMut, Display, Div, FromStr, Mul, MulAssign, Sub, SubAssign,
};
use ethers::types::U256;
use num::{bigint::ToBigInt, pow::Pow};
use serde::{Deserialize, Serialize};

use super::{BigInt, BigUint};

#[derive(
    Display,
    FromStr,
    Debug,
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
pub struct BigDecimal(pub InnerBigDecimal);

impl BigDecimal {
    pub fn zero() -> Self {
        Self(InnerBigDecimal::zero())
    }

    pub fn with_scale(&self, new_scale: i64) -> Self {
        Self(self.0.with_scale(new_scale))
    }

    pub fn pow(&self, rhs: u32) -> Self {
        let mut out = self.clone();
        for _ in 1..rhs {
            out *= self.clone();
        }
        out
    }
}

impl Pow<u32> for BigDecimal {
    type Output = BigDecimal;

    fn pow(self, rhs: u32) -> Self::Output {
        if self.0.is_zero() {
            Self(InnerBigDecimal::zero())
        } else if self.0.is_one() {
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

impl Zero for BigDecimal {
    fn is_zero(&self) -> bool {
        self.0.is_zero()
    }

    fn set_zero(&mut self) {
        self.0.set_zero()
    }

    fn zero() -> Self {
        Self(InnerBigDecimal::zero())
    }
}

impl From<i64> for BigDecimal {
    fn from(value: i64) -> Self {
        Self(InnerBigDecimal::from_i64(value).unwrap())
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

// #[cfg(test)]
// mod test {
//     use super::*;

//     #[test]
//     fn test_display() {
//         let value_str = "1234.1";
//         let value = value_str.parse::<BigDecimal>().unwrap();
//         assert_eq!(format!("{:#}", value), value_str);
//         assert_eq!(format!("{}", value), value_str);
//     }

//     #[test]
//     fn test_serialize_json() {
//         // zero
//         let value = "0";
//         let serialized = serde_json::to_string(&value.parse::<BigDecimal>().unwrap()).unwrap();
//         assert_eq!(serialized, format!("\"{value}\""));

//         // non-zero int
//         let value = "190";
//         let serialized = serde_json::to_string(&value.parse::<BigDecimal>().unwrap()).unwrap();
//         assert_eq!(serialized, format!("\"{value}\""));

//         // non-zero
//         let value = "4.111";
//         let serialized = serde_json::to_string(&value.parse::<BigDecimal>().unwrap()).unwrap();
//         assert_eq!(serialized, format!("\"{value}\""));
//     }

//     #[test]
//     fn test_deserialize_json() {
//         // missing quotes int
//         let value = "1562";
//         let deserialized: BigDecimal = serde_json::from_str(value).unwrap();
//         assert_eq!(deserialized, value.parse::<BigDecimal>().unwrap());

//         // missing quotes
//         let value = "1562.19";
//         let deserialized: BigDecimal = serde_json::from_str(value).unwrap();
//         assert_eq!(
//             deserialized.with_scale(2),
//             value.parse::<BigDecimal>().unwrap().with_scale(2)
//         );

//         // zero
//         let value = "0";
//         let deserialized: BigDecimal = serde_json::from_str(&format!("\"{value}\"")).unwrap();
//         assert_eq!(deserialized, value.parse::<BigDecimal>().unwrap());

//         // positive int
//         let value = "100";
//         let deserialized: BigDecimal = serde_json::from_str(&format!("\"{value}\"")).unwrap();
//         assert_eq!(deserialized, value.parse::<BigDecimal>().unwrap());

//         // positive
//         let value = "100.195634";
//         let deserialized: BigDecimal = serde_json::from_str(&format!("\"{value}\"")).unwrap();
//         assert_eq!(deserialized, value.parse::<BigDecimal>().unwrap());

//         // negative int
//         let value = "-1700";
//         let deserialized: BigDecimal = serde_json::from_str(&format!("\"{value}\"")).unwrap();
//         assert_eq!(deserialized, value.parse::<BigDecimal>().unwrap());

//         // negative
//         let value = "-200.195634";
//         let deserialized: BigDecimal = serde_json::from_str(&format!("\"{value}\"")).unwrap();
//         assert_eq!(deserialized, value.parse::<BigDecimal>().unwrap());

//         // invalid characters
//         let value = "foo";
//         assert!(serde_json::from_str::<BigDecimal>(&format!("\"{value}\""))
//             .is_err_and(|err| err.is_data()));
//     }

//     #[test]
//     fn test_eq() {
//         let a = "0".parse::<BigDecimal>().unwrap();
//         let b = "0".parse::<BigDecimal>().unwrap();
//         assert_eq!(a, b);

//         let a = "0.12".parse::<BigDecimal>().unwrap();
//         let b = "0.12".parse::<BigDecimal>().unwrap();
//         assert_eq!(a, b);

//         let a = "0".parse::<BigDecimal>().unwrap();
//         let b = "1".parse::<BigDecimal>().unwrap();
//         assert_ne!(a, b);

//         let a = "0.19".parse::<BigDecimal>().unwrap();
//         let b = "1.19".parse::<BigDecimal>().unwrap();
//         assert_ne!(a, b);

//         let a = "19.18".parse::<BigDecimal>().unwrap();
//         let b = "19.179999999".parse::<BigDecimal>().unwrap();
//         assert_ne!(a, b);

//         let a = "17000".parse::<BigDecimal>().unwrap();
//         let b = a.clone();
//         assert_eq!(a, b);
//     }

//     #[test]
//     fn test_ord() {
//         let a = "0".parse::<BigDecimal>().unwrap();
//         let b = "0".parse::<BigDecimal>().unwrap();
//         assert!(a == b);
//         assert!(a >= b);
//         assert!(a <= b);
//         assert!(b >= a);
//         assert!(b <= a);

//         let a = "0.19027661".parse::<BigDecimal>().unwrap();
//         let b = "0.19027661".parse::<BigDecimal>().unwrap();
//         assert!(a == b);
//         assert!(a >= b);
//         assert!(a <= b);
//         assert!(b >= a);
//         assert!(b <= a);

//         let a = "10093478928347492837419802374198234"
//             .parse::<BigDecimal>()
//             .unwrap();
//         let b = "8231475912834798132741982347109237419823749"
//             .parse::<BigDecimal>()
//             .unwrap();
//         assert!(a < b);
//         assert!(a <= b);

//         let a = "10093478928347492837419802374198234.1991"
//             .parse::<BigDecimal>()
//             .unwrap();
//         let b = "8231475912834798132741982347109237419823749.1991"
//             .parse::<BigDecimal>()
//             .unwrap();
//         assert!(a < b);
//         assert!(a <= b);

//         let a = "1212890374081923740198234".parse::<BigDecimal>().unwrap();
//         let b = "0".parse::<BigDecimal>().unwrap();
//         assert!(a > b);
//         assert!(a >= b);

//         let a = "1212890374081923740198234.99"
//             .parse::<BigDecimal>()
//             .unwrap();
//         let b = "0.99".parse::<BigDecimal>().unwrap();
//         assert!(a > b);
//         assert!(a >= b);
//     }

//     #[test]
//     fn test_add() {
//         let a = "0".parse::<BigDecimal>().unwrap();
//         let b = "0".parse::<BigDecimal>().unwrap();
//         assert_eq!(a.clone() + b, a);

//         let a = "0.19".parse::<BigDecimal>().unwrap();
//         let b = "0.19".parse::<BigDecimal>().unwrap();
//         assert_eq!(a + b, "0.38".parse::<BigDecimal>().unwrap());

//         let a = "1".parse::<BigDecimal>().unwrap();
//         let b = "2".parse::<BigDecimal>().unwrap();
//         assert_eq!(a + b, "3".parse::<BigDecimal>().unwrap());

//         let a = "1.77".parse::<BigDecimal>().unwrap();
//         let b = "2.77".parse::<BigDecimal>().unwrap();
//         assert_eq!(a + b, "4.54".parse::<BigDecimal>().unwrap());

//         let mut a = "0".parse::<BigDecimal>().unwrap();
//         let b = "0".parse::<BigDecimal>().unwrap();
//         a += b;
//         assert_eq!(a, "0".parse::<BigDecimal>().unwrap());

//         let mut a = "0.40".parse::<BigDecimal>().unwrap();
//         let b = "0.30".parse::<BigDecimal>().unwrap();
//         a += b;
//         assert_eq!(a, "0.70".parse::<BigDecimal>().unwrap());

//         let mut a = "1".parse::<BigDecimal>().unwrap();
//         let b = "2".parse::<BigDecimal>().unwrap();
//         a += b;
//         assert_eq!(a, "3".parse::<BigDecimal>().unwrap());

//         let mut a = "1.90".parse::<BigDecimal>().unwrap();
//         let b = "2.10".parse::<BigDecimal>().unwrap();
//         a += b;
//         assert_eq!(a, "4".parse::<BigDecimal>().unwrap());
//     }

//     #[test]
//     fn test_sub() {
//         let a = "0".parse::<BigDecimal>().unwrap();
//         let b = "0".parse::<BigDecimal>().unwrap();
//         assert_eq!(a.clone() - b, a);

//         let a = "0.20".parse::<BigDecimal>().unwrap();
//         let b = "0.50".parse::<BigDecimal>().unwrap();
//         assert_eq!(a.clone() - b, "-0.30".parse::<BigDecimal>().unwrap());

//         let a = "2".parse::<BigDecimal>().unwrap();
//         let b = "1".parse::<BigDecimal>().unwrap();
//         assert_eq!(a - b, "1".parse::<BigDecimal>().unwrap());

//         let a = "2.20".parse::<BigDecimal>().unwrap();
//         let b = "1.15".parse::<BigDecimal>().unwrap();
//         assert_eq!(a - b, "1.05".parse::<BigDecimal>().unwrap());

//         let mut a = "0".parse::<BigDecimal>().unwrap();
//         let b = "0".parse::<BigDecimal>().unwrap();
//         a -= b;
//         assert_eq!(a, "0".parse::<BigDecimal>().unwrap());

//         let mut a = "0.20".parse::<BigDecimal>().unwrap();
//         let b = "0.50".parse::<BigDecimal>().unwrap();
//         a -= b;
//         assert_eq!(a, "-0.30".parse::<BigDecimal>().unwrap());

//         let mut a = "2".parse::<BigDecimal>().unwrap();
//         let b = "1".parse::<BigDecimal>().unwrap();
//         a -= b;
//         assert_eq!(a, "1".parse::<BigDecimal>().unwrap());

//         let mut a = "2.20".parse::<BigDecimal>().unwrap();
//         let b = "1.15".parse::<BigDecimal>().unwrap();
//         a -= b;
//         assert_eq!(a, "1.05".parse::<BigDecimal>().unwrap());
//     }

//     #[test]
//     fn test_mul() {
//         let a = "0".parse::<BigDecimal>().unwrap();
//         let b = "0".parse::<BigDecimal>().unwrap();
//         assert_eq!(a * b, "0".parse::<BigDecimal>().unwrap());

//         let a = "0.20".parse::<BigDecimal>().unwrap();
//         let b = "0.40".parse::<BigDecimal>().unwrap();
//         assert_eq!(a * b, "0.08".parse::<BigDecimal>().unwrap());

//         let a = "1".parse::<BigDecimal>().unwrap();
//         let b = "2".parse::<BigDecimal>().unwrap();
//         assert_eq!(a * b, "2".parse::<BigDecimal>().unwrap());

//         let a = "1.90".parse::<BigDecimal>().unwrap();
//         let b = "2.1789".parse::<BigDecimal>().unwrap();
//         assert_eq!(a * b, "4.13991".parse::<BigDecimal>().unwrap());

//         let mut a = "0".parse::<BigDecimal>().unwrap();
//         let b = "0".parse::<BigDecimal>().unwrap();
//         a *= b;
//         assert_eq!(a, "0".parse::<BigDecimal>().unwrap());

//         let mut a = "0.20".parse::<BigDecimal>().unwrap();
//         let b = "0.40".parse::<BigDecimal>().unwrap();
//         a *= b;
//         assert_eq!(a, "0.08".parse::<BigDecimal>().unwrap());

//         let mut a = "1".parse::<BigDecimal>().unwrap();
//         let b = "2".parse::<BigDecimal>().unwrap();
//         a *= b;
//         assert_eq!(a, "2".parse::<BigDecimal>().unwrap());

//         let mut a = "1.90".parse::<BigDecimal>().unwrap();
//         let b = "2.1789".parse::<BigDecimal>().unwrap();
//         a *= b;
//         assert_eq!(a, "4.13991".parse::<BigDecimal>().unwrap());
//     }

//     #[test]
//     fn test_div() {
//         let a = "0".parse::<BigDecimal>().unwrap();
//         let b = "1".parse::<BigDecimal>().unwrap();
//         assert_eq!(a / b, "0".parse::<BigDecimal>().unwrap());

//         let a = "0.90".parse::<BigDecimal>().unwrap().with_scale(2);
//         let b = "1.00000001".parse::<BigDecimal>().unwrap().with_scale(8);
//         assert_eq!(
//             (a / b).with_scale(9),
//             "0.899999991".parse::<BigDecimal>().unwrap().with_scale(9)
//         );

//         let a = "2.190".parse::<BigDecimal>().unwrap().with_scale(3);
//         let b = "1.091".parse::<BigDecimal>().unwrap().with_scale(3);
//         assert_eq!(
//             (a / b).with_scale(11),
//             "2.00733272227"
//                 .parse::<BigDecimal>()
//                 .unwrap()
//                 .with_scale(11)
//         );
//     }

//     #[test]
//     fn test_zero() {
//         assert_eq!(BigDecimal::zero() "0".parse::<BigDecimal>().unwrap());

//         let mut value = "1".parse::<BigDecimal>().unwrap();
//         assert!(!value.is_zero());
//         value.set_zero();
//         assert!(value.is_zero());

//         assert!(BigDecimal::zero().is_zero());
//     }

//     #[test]
//     fn test_pow() {
//         let value = "0".parse::<BigDecimal>().unwrap();
//         let value = value.pow(100029);
//         assert!(value.is_zero());

//         let value = "1".parse::<BigDecimal>().unwrap();
//         let value = value.pow(10);
//         assert!(value.is_one());

//         let value = "2".parse::<BigDecimal>().unwrap();
//         let value = value.pow(10);
//         assert_eq!(value, "1024".parse::<BigDecimal>().unwrap());
//     }
// }
