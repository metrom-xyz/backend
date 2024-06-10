use std::fmt::{Display, Formatter};

use derive_more::{Deref, FromStr};
use diesel::{
    deserialize::{self, FromSql, FromSqlRow},
    expression::AsExpression,
    pg::{Pg, PgValue},
    serialize::{self, ToSql},
    sql_types::Bytea,
};
use ethers::{types::Address as EthersAddress, utils::hex::ToHexExt};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::types::Bytes;

#[derive(
    Serialize,
    Deserialize,
    FromSqlRow,
    AsExpression,
    Deref,
    FromStr,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Clone,
    Copy,
)]
#[diesel(sql_type = Bytea)]
pub struct Address(EthersAddress);

impl Address {
    pub fn new(value: EthersAddress) -> Self {
        Self(value)
    }

    pub fn zero() -> Self {
        Self(EthersAddress::zero())
    }

    pub fn random() -> Self {
        Self(EthersAddress::random())
    }

    pub fn unwrap(self) -> EthersAddress {
        self.0
    }
}

#[derive(Error, Debug)]
pub enum AddressFromBytesError {
    #[error("Invalid bytes length {0}")]
    InvalidLength(usize),
}

impl TryFrom<Bytes> for Address {
    type Error = AddressFromBytesError;

    fn try_from(value: Bytes) -> Result<Self, Self::Error> {
        let value_len = value.len();
        if value_len != 20 {
            Err(AddressFromBytesError::InvalidLength(value_len))?
        } else {
            let raw: [u8; 20] = value.as_ref().try_into().unwrap();
            Ok(Self(EthersAddress::from_slice(&raw)))
        }
    }
}

impl Display for Address {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.encode_hex_with_prefix())
    }
}

impl FromSql<Bytea, Pg> for Address {
    fn from_sql(bytes: PgValue) -> deserialize::Result<Self> {
        let value = <Vec<u8> as FromSql<Bytea, Pg>>::from_sql(bytes)?;
        Ok(Address(EthersAddress::from_slice(value.as_slice())))
    }
}

impl ToSql<Bytea, Pg> for Address {
    fn to_sql<'b>(&'b self, out: &mut serialize::Output<'b, '_, Pg>) -> serialize::Result {
        let value = self.0.as_bytes();
        <&[u8] as ToSql<Bytea, Pg>>::to_sql(&value, &mut out.reborrow())
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_display() {
        let value_str = "0x0000000000000000000000000000000000000000";
        let value = value_str.parse::<Address>().unwrap();
        assert_eq!(format!("{:#}", value), value_str);
        assert_eq!(format!("{}", value), value_str);
    }

    #[test]
    fn test_serialize_json() {
        // zero address
        let value = "0x0000000000000000000000000000000000000000";
        let serialized = serde_json::to_string(&value.parse::<Address>().unwrap()).unwrap();
        assert_eq!(serialized, format!("\"{value}\""));

        // non zero address
        let value = "0x0000000000000000000000000000000000000f00";
        let serialized = serde_json::to_string(&value.parse::<Address>().unwrap()).unwrap();
        assert_eq!(serialized, format!("\"{value}\""));
    }

    #[test]
    fn test_deserialize_json() {
        // missing quotes
        let value = "0x0000000000000000000000000000000000000000";
        assert!(serde_json::from_str::<Address>(value).is_err_and(|err| err.is_data()));

        // zero address
        let value = "0x0000000000000000000000000000000000000000";
        let deserialized: Address = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<Address>().unwrap());

        // non zero address
        let value = "0x0000000000000000000000000000000000000f00";
        let deserialized: Address = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<Address>().unwrap());

        // missing bytes
        let value = "0x0";
        assert!(serde_json::from_str::<Address>(&format!("\"{value}\""))
            .is_err_and(|err| err.is_data()));

        // missing prefix
        let value = "0000000000000000000000000000000000000000";
        let deserialized: Address = serde_json::from_str(&format!("\"{value}\"")).unwrap();
        assert_eq!(deserialized, value.parse::<Address>().unwrap());

        // invalid character
        let value = "z000000000000000000000000000000000000000";
        assert!(serde_json::from_str::<Address>(&format!("\"{value}\""))
            .is_err_and(|err| err.is_data()));
    }

    #[test]
    fn test_eq() {
        let a = "0x0000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let b = "0x0000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        assert_eq!(a, b);

        let a = "0x0000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let b = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn test_ord() {
        let a = "0x0000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let b = "0x0000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        assert!(a == b);
        assert!(a >= b);
        assert!(a <= b);
        assert!(b >= a);
        assert!(b <= a);

        let a = "0x0000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let b = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        assert!(a < b);
        assert!(a <= b);

        let a = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let b = "0x0000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        assert!(a > b);
        assert!(a >= b);

        let a = "0xff00000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let b = "0x0000000000000000000000000000000000001234"
            .parse::<Address>()
            .unwrap();
        assert!(a > b);
        assert!(a >= b);

        let a = "0xff000000000000ffff0000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let b = "0xfff0000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        assert!(b > a);
        assert!(b >= a);
    }

    #[test]
    fn test_from_bytes() {
        // empty bytes
        let address: Result<Address, AddressFromBytesError> = Bytes::empty().try_into();
        assert!(address.is_err());

        // zero bytes with less than 20 in length
        let address: Result<Address, AddressFromBytesError> = Bytes::new(vec![0u8; 10]).try_into();
        assert!(address.is_err());

        // zero bytes with 20 in length
        let address: Address = Bytes::new(vec![0u8; 20]).try_into().unwrap();
        assert_eq!(address, Address::zero());

        // non-zero bytes with less than 20 in length
        let address: Result<Address, AddressFromBytesError> = Bytes::new(vec![1u8; 10]).try_into();
        assert!(address.is_err());

        // non-zero bytes with 20 in length
        let address: Address = Bytes::new(vec![2u8; 20]).try_into().unwrap();
        assert_eq!(
            address,
            "0202020202020202020202020202020202020202"
                .parse::<Address>()
                .unwrap()
        );

        // more than 20 bytes
        let address: Result<Address, AddressFromBytesError> = Bytes::new(vec![2u8; 21]).try_into();
        assert!(address.is_err());
    }
}
