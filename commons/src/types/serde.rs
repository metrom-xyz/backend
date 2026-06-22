use std::str::FromStr;

use alloy::{
    hex::{FromHex, ToHexExt},
    primitives::{B256, Bytes, I256, U64, U256},
};
use derive_more::Display;
#[cfg(feature = "diesel")]
use diesel::{
    deserialize::{self, FromSql},
    pg::{Pg, PgValue, data_types::PgNumeric},
    serialize::{self, Output, ToSql},
    sql_types::{Bytea, Double, Integer, Numeric},
};

use crate::types::{address::Address, amm_pool_id::AmmPoolId};

macro_rules! impl_serde_type {
    (name: $name:ident, inner_type: $type:ty, ser: $ser:expr, de: $de:expr, sql_type: $sql:ty, to_sql: $to_sql:expr, from_sql: $from_sql:expr, derives: $( $derive:ident ),*) => {
        #[derive($($derive,)*)]
        pub struct $name(pub $type);

        #[cfg(feature = "diesel")]
        impl ToSql<$sql, Pg> for $name {
            fn to_sql<'b>(&'b self, out: &mut Output<'b, '_, Pg>) -> serialize::Result {
                ToSql::<$sql, Pg>::to_sql(&$to_sql(&self.0), &mut out.reborrow())
            }
        }

        #[cfg(feature = "diesel")]
        impl FromSql<$sql, Pg> for $name {
            fn from_sql(value: PgValue<'_>) -> deserialize::Result<Self> {
                Ok(Self($from_sql(FromSql::<$sql, Pg>::from_sql(value)?)?))
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct Visitor;

                impl<'de> serde::de::Visitor<'de> for Visitor {
                    type Value = $name;

                    fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                        formatter.write_str("an integer string")
                    }

                    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
                    where
                        E: serde::de::Error,
                    {
                        Ok($name($de(&value).map_err(|err| {
                            E::custom(format!("invalid string {}: {}", value, err))
                        })?))
                    }

                    fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
                    where
                        E: serde::de::Error,
                    {
                        Ok($name($de(&value).map_err(|err| {
                            E::custom(format!("invalid string {}: {}", value, err))
                        })?))
                    }
                }

                deserializer.deserialize_any(Visitor)
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: serde::Serializer,
            {
                serializer.serialize_str(&$ser(&self.0))
            }
        }

        impl From<$type> for $name {
            fn from(value: $type) -> Self {
                Self(value)
            }
        }
    };
}

// fixed bytes
impl_serde_type! {
    name: SerdeAddress,
    inner_type: Address,
    ser: Address::encode_hex_with_prefix,
    de: Address::from_hex,
    sql_type: Bytea,
    to_sql: Address::as_slice,
    from_sql: |bytes: Vec<u8>| Address::try_from(bytes.as_slice()),
    derives: Debug, Clone, Copy
}
impl_serde_type! {
    name: SerdeB256,
    inner_type: B256,
    ser: B256::encode_hex_with_prefix,
    de: B256::from_hex,
    sql_type: Bytea,
    to_sql: B256::as_slice,
    from_sql: |bytes: Vec<u8>| B256::try_from(bytes.as_slice()),
    derives: Debug, Clone, Copy
}
impl_serde_type! {
    name: SerdeAmmPoolId,
    inner_type: AmmPoolId,
    ser: AmmPoolId::encode_hex_with_prefix,
    de: AmmPoolId::from_hex,
    sql_type: Bytea,
    to_sql: |value: &AmmPoolId| value.0.as_slice().to_vec(),
    from_sql: |bytes: Vec<u8>| Address::try_from(bytes.as_slice()).map(AmmPoolId::from),
    derives: Debug, Clone, Copy
}

// dynamic bytes
impl_serde_type! {
    name: SerdeBytes,
    inner_type: Bytes,
    ser: Bytes::encode_hex_with_prefix,
    de: Bytes::from_hex,
    sql_type: Bytea,
    to_sql: |value: &Bytes| (&value).to_vec(),
    from_sql: |bytes: Vec<u8>| -> deserialize::Result<Bytes> { Ok(Bytes::from(bytes)) },
    derives: Debug, Clone
}

// integers
impl_serde_type! {
    name: SerdeU256,
    inner_type: U256,
    ser: U256::to_string,
    de: |value| U256::from_str_radix(value, 10),
    sql_type: Numeric,
    to_sql: |value: &U256| u256_to_pg_numeric(*value),
    from_sql: pg_numeric_to_u256,
    derives: Debug, Clone, Copy
}
impl_serde_type! {
    name: SerdeU64,
    inner_type: U64,
    ser: U64::to_string,
    de: |value| U64::from_str_radix(value, 10),
    sql_type: Numeric,
    to_sql: |value: &U64| u256_to_pg_numeric(U256::from(value.to::<u64>())),
    from_sql: |numeric: PgNumeric| -> deserialize::Result<U64> {
        Ok(U64::from(
            u64::try_from(pg_numeric_to_u256(numeric)?)
                .map_err(|_| "numeric value overflows U64")?,
        ))
    },
    derives: Debug, Clone, Copy
}
impl_serde_type! {
    name: SerdeI256,
    inner_type: I256,
    ser: I256::to_string,
    de: I256::from_dec_str,
    sql_type: Numeric,
    to_sql: |value: &I256| i256_to_pg_numeric(*value),
    from_sql: pg_numeric_to_i256,
    derives: Debug, Clone, Copy
}
impl_serde_type! {
    name: SerdeNativeI32,
    inner_type: i32,
    ser: i32::to_string,
    de: i32::from_str,
    sql_type: Integer,
    to_sql: |value: &i32| *value,
    from_sql: |value: i32| -> deserialize::Result<i32> { Ok(value) },
    derives: Debug, Clone, Copy, Eq, PartialEq, Hash, Display
}

// decimals
impl_serde_type! {
    name: SerdeF64,
    inner_type: f64,
    ser: f64::to_string,
    de: <f64 as FromStr>::from_str,
    sql_type: Double,
    to_sql: |value: &f64| *value,
    from_sql: |value: f64| -> deserialize::Result<f64> { Ok(value) },
    derives: Debug, Clone, Copy
}

#[derive(Debug, Clone, Copy)]
pub struct SerdeU256Native(pub U256);

impl<'de> serde::Deserialize<'de> for SerdeU256Native {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct Visitor;

        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = SerdeU256Native;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("an integer string")
            }

            fn visit_u128<E>(self, value: u128) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(SerdeU256Native(
                    U256::from_str_radix(&value.to_string(), 10)
                        .map_err(|err| E::custom(format!("invalid string {}: {}", value, err)))?,
                ))
            }
        }

        deserializer.deserialize_u128(Visitor)
    }
}

#[cfg(feature = "diesel")]
const NUMERIC_BASE: u64 = 10_000;

#[cfg(feature = "diesel")]
fn u256_to_pg_numeric(mut value: U256) -> PgNumeric {
    let base = U256::from(NUMERIC_BASE);
    let mut digits = Vec::new();
    while !value.is_zero() {
        let (quotient, remainder) = value.div_rem(base);
        digits.push(remainder.to::<u64>() as i16);
        value = quotient;
    }
    digits.reverse();
    let weight = digits.len().saturating_sub(1) as i16;
    PgNumeric::Positive {
        weight,
        scale: 0,
        digits,
    }
}

#[cfg(feature = "diesel")]
fn pg_numeric_magnitude(weight: i16, digits: &[i16]) -> deserialize::Result<U256> {
    let base = U256::from(NUMERIC_BASE);
    let mut result = U256::ZERO;
    for digit in digits {
        result = result
            .checked_mul(base)
            .and_then(|value| value.checked_add(U256::from(*digit as u64)))
            .ok_or("numeric value overflows U256")?;
    }
    let trailing = (weight as i64 + 1) - digits.len() as i64;
    for _ in 0..trailing.max(0) {
        result = result
            .checked_mul(base)
            .ok_or("numeric value overflows U256")?;
    }
    Ok(result)
}

#[cfg(feature = "diesel")]
fn i256_to_pg_numeric(value: I256) -> PgNumeric {
    match u256_to_pg_numeric(value.unsigned_abs()) {
        PgNumeric::Positive {
            weight,
            scale,
            digits,
        } if value.is_negative() => PgNumeric::Negative {
            weight,
            scale,
            digits,
        },
        numeric => numeric,
    }
}

#[cfg(feature = "diesel")]
fn pg_numeric_to_u256(numeric: PgNumeric) -> deserialize::Result<U256> {
    match numeric {
        PgNumeric::Positive { weight, digits, .. } => pg_numeric_magnitude(weight, &digits),
        PgNumeric::Negative { .. } => Err("negative numeric for unsigned value".into()),
        PgNumeric::NaN => Err("NaN numeric".into()),
    }
}

#[cfg(feature = "diesel")]
fn pg_numeric_to_i256(numeric: PgNumeric) -> deserialize::Result<I256> {
    let (negative, weight, digits) = match numeric {
        PgNumeric::Positive { weight, digits, .. } => (false, weight, digits),
        PgNumeric::Negative { weight, digits, .. } => (true, weight, digits),
        PgNumeric::NaN => return Err("NaN numeric".into()),
    };
    let magnitude = pg_numeric_magnitude(weight, &digits)?;
    let signed = I256::try_from(magnitude).map_err(|_| "numeric value overflows I256")?;
    Ok(if negative { -signed } else { signed })
}

#[cfg(all(test, feature = "diesel"))]
mod test {
    use super::*;

    #[test]
    fn test_u256_pg_numeric_round_trip() {
        for value in [
            U256::ZERO,
            U256::from(1u64),
            U256::from(9_999u64),
            U256::from(10_000u64),
            U256::from(12_345u64),
            U256::from(u64::MAX),
            U256::from(u128::MAX),
            U256::MAX,
        ] {
            let numeric = u256_to_pg_numeric(value);
            assert_eq!(pg_numeric_to_u256(numeric).unwrap(), value, "value {value}");
        }
    }

    #[test]
    fn test_u256_pg_numeric_digit_groups() {
        let PgNumeric::Positive {
            weight,
            scale,
            digits,
        } = u256_to_pg_numeric(U256::from(12_345u64))
        else {
            panic!("expected positive numeric");
        };
        assert_eq!(weight, 1);
        assert_eq!(scale, 0);
        assert_eq!(digits, vec![1, 2345]);
    }

    #[test]
    fn test_i256_pg_numeric_round_trip() {
        for value in [
            I256::ZERO,
            I256::ONE,
            I256::try_from(12_345).unwrap(),
            I256::try_from(-12_345).unwrap(),
            I256::MAX,
            -I256::MAX,
        ] {
            let numeric = i256_to_pg_numeric(value);
            assert_eq!(pg_numeric_to_i256(numeric).unwrap(), value, "value {value}");
        }
    }

    #[test]
    fn test_i256_negative_encodes_negative_numeric() {
        assert!(matches!(
            i256_to_pg_numeric(I256::try_from(-7).unwrap()),
            PgNumeric::Negative { .. }
        ));
        assert!(matches!(
            i256_to_pg_numeric(I256::try_from(7).unwrap()),
            PgNumeric::Positive { .. }
        ));
    }

    #[test]
    fn test_pg_numeric_to_u256_rejects_non_positive() {
        let negative = PgNumeric::Negative {
            weight: 0,
            scale: 0,
            digits: vec![1],
        };
        assert!(pg_numeric_to_u256(negative).is_err());
        assert!(pg_numeric_to_u256(PgNumeric::NaN).is_err());
    }

    #[test]
    fn test_pg_numeric_to_i256_rejects_nan() {
        assert!(pg_numeric_to_i256(PgNumeric::NaN).is_err());
    }
}
