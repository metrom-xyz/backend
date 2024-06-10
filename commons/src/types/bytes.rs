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

use crate::types::{Address, Bytes32};

#[derive(FromSqlRow, AsExpression, Clone, Eq, PartialEq, Hash, PartialOrd, Ord, Deref)]
#[diesel(sql_type = Bytea)]
pub struct Bytes(Vec<u8>);

impl Bytes {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub fn empty() -> Self {
        Self(vec![])
    }
}

impl serde::Serialize for Bytes {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> serde::Deserialize<'de> for Bytes {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct BytesVisitor;

        impl<'de> de::Visitor<'de> for BytesVisitor {
            type Value = Bytes;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a bytes-like string")
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(value
                    .parse::<Bytes>()
                    .map_err(|err| E::custom(format!("invalid string {}: {}", value, err)))?)
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                Ok(value
                    .parse::<Bytes>()
                    .map_err(|err| E::custom(format!("invalid string {}: {}", value, err)))?)
            }
        }

        deserializer.deserialize_any(BytesVisitor)
    }
}

impl From<&Address> for Bytes {
    fn from(value: &Address) -> Self {
        Self(value.as_bytes().to_vec())
    }
}

impl From<Address> for Bytes {
    fn from(value: Address) -> Self {
        Self(value.as_bytes().to_vec())
    }
}

impl From<Bytes32> for Bytes {
    fn from(value: Bytes32) -> Self {
        Self(value.as_slice().to_vec())
    }
}

impl FromStr for Bytes {
    type Err = rustc_hex::FromHexError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let value = if value.starts_with("0x") {
            &value[2..]
        } else {
            value
        };

        Ok(Self(value.from_hex()?))
    }
}

impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        self.0.as_slice()
    }
}

impl Display for Bytes {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        let as_str: String = self.0.as_slice().to_hex();
        write!(f, "0x{}", as_str)
    }
}

impl Debug for Bytes {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        let as_str: String = self.0.as_slice().to_hex();
        write!(f, "0x{}", as_str)
    }
}

impl FromSql<Bytea, Pg> for Bytes {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        let value = <Vec<u8> as FromSql<Bytea, Pg>>::from_sql(bytes)?;
        Ok(Self(value))
    }
}

impl ToSql<Bytea, Pg> for Bytes {
    fn to_sql<'b>(&'b self, out: &mut serialize::Output<'b, '_, Pg>) -> serialize::Result {
        <Vec<u8> as ToSql<Bytea, Pg>>::to_sql(&self.0, &mut out.reborrow())
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_from_str_invalid() {
        assert!("z".parse::<Bytes>().is_err());
    }

    #[test]
    fn test_from_str() {
        // empty string
        assert_eq!("".parse::<Bytes>().unwrap(), Bytes::new(vec![]));

        // without 0x prefix
        assert_eq!(
            "1234a0".parse::<Bytes>().unwrap(),
            Bytes::new(vec![18u8, 52u8, 160u8])
        );

        // with 0x prefix
        assert_eq!(
            "0x1234".parse::<Bytes>().unwrap(),
            Bytes::new(vec![18u8, 52u8])
        );
    }

    #[test]
    fn test_display() {
        // empty bytes
        let value = "".parse::<Bytes>().unwrap();
        assert_eq!(format!("{:#}", value), "0x");
        assert_eq!(format!("{}", value), "0x");

        // with 0x prefix
        let value_str = "0x1234";
        let value = value_str.parse::<Bytes>().unwrap();
        assert_eq!(format!("{:#}", value), value_str);
        assert_eq!(format!("{}", value), value_str);

        // without 0x prefix
        let value_str = "1234";
        let value = value_str.parse::<Bytes>().unwrap();
        assert_eq!(format!("{:#}", value), format!("0x{value_str}"));
        assert_eq!(format!("{}", value), format!("0x{value_str}"));
    }

    #[test]
    fn test_debug() {
        // empty bytes
        let value = "".parse::<Bytes>().unwrap();
        assert_eq!(format!("{:?}", value), "0x");

        // with 0x prefix
        let value_str = "0x1234";
        let value = value_str.parse::<Bytes>().unwrap();
        assert_eq!(format!("{:?}", value), value_str);

        // without 0x prefix
        let value_str = "1234";
        let value = value_str.parse::<Bytes>().unwrap();
        assert_eq!(format!("{:?}", value), format!("0x{value_str}"));
    }

    #[test]
    fn test_serialize_json() {
        // empty
        let value = "";
        let serialized = serde_json::to_string(&value.parse::<Bytes>().unwrap()).unwrap();
        assert_eq!(serialized, format!("\"0x{value}\""));

        // non-zero without prefix
        let value = "03";
        let serialized = serde_json::to_string(&value.parse::<Bytes>().unwrap()).unwrap();
        assert_eq!(serialized, format!("\"0x{value}\""));

        // non-zero with prefix
        let value = "0x01";
        let serialized = serde_json::to_string(&value.parse::<Bytes>().unwrap()).unwrap();
        assert_eq!(serialized, format!("\"{value}\""));
    }

    #[test]
    fn test_deserialize_json() {
        // missing quotes
        let value = "1562";
        assert!(serde_json::from_str::<Bytes>(value).is_err_and(|err| err.is_data()));

        // zero
        let value = "00";
        let deserialized: Bytes = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<Bytes>().unwrap());

        // without prefix
        let value = "1000";
        let deserialized: Bytes = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<Bytes>().unwrap());

        // with prefix
        let value = "0x1000";
        let deserialized: Bytes = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<Bytes>().unwrap());

        // invalid length
        let value = "0x200";
        assert!(
            serde_json::from_str::<Bytes>(&format!("\"{value}\"")).is_err_and(|err| err.is_data())
        );

        // invalid characters
        let value = "foo";
        assert!(
            serde_json::from_str::<Bytes>(&format!("\"{value}\"")).is_err_and(|err| err.is_data())
        );
    }

    #[test]
    fn test_from_address() {
        // zero address
        let bytes_from_address: Bytes = Address::zero().into();
        assert_eq!(bytes_from_address, Bytes::new(vec![0u8; 20]));

        // non-zero address
        let address_bytes = vec![1u8; 20];
        let bytes_from_address: Bytes =
            Address::new(ethers::types::Address::from_slice(&address_bytes)).into();
        assert_eq!(bytes_from_address, Bytes::new(address_bytes));
    }

    #[test]
    fn test_from_address_ref() {
        // zero address
        let bytes_from_address: Bytes = (&Address::zero()).into();
        assert_eq!(bytes_from_address, Bytes::new(vec![0u8; 20]));

        // non-zero address
        let address_bytes = vec![1u8; 20];
        let bytes_from_address: Bytes =
            (&Address::new(ethers::types::Address::from_slice(&address_bytes))).into();
        assert_eq!(bytes_from_address, Bytes::new(address_bytes));
    }
}
