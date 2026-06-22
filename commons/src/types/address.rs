use std::{
    fmt::{Debug, Display},
    str::{FromStr, Utf8Error},
};

use alloy::{
    hex::{FromHex, FromHexError, ToHexExt},
    primitives::{Address as B160Address, B256, Bytes, FixedBytes, wrap_fixed_bytes},
};
use postgres_types::{FromSql, ToSql};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;

use crate::types::amm_pool_id::AmmPoolId;

wrap_fixed_bytes!(pub struct B256Address<32>;);

/// Max length of a `B256Tagged` type specifier (the `module::NAME` suffix), in
/// bytes. Move identifiers are short in practice; encoding rejects (never
/// truncates) anything longer.
const SPECIFIER_MAX_LEN: usize = 64;
/// Contiguous buffer for a tagged address: 32-byte package + specifier.
const TAGGED_BUF_LEN: usize = 32 + SPECIFIER_MAX_LEN;

// this is a generalized version of an on-chain "address" representation,
// to accomodate for non-EVM chains

#[derive(Debug, Copy, Clone, Eq, PartialEq, PartialOrd, Ord, Hash)]
pub enum Address {
    /// EVM-style 160 bits address
    B160(B160Address),
    /// Generic 256 bits address (compatible with the Aptos format, for example)
    B256(B256Address),
    /// Sui-style identity carrying a Move type specifier: a 32-byte package
    /// address plus a UTF-8 `module::NAME` suffix. Stored contiguously as
    /// `package (32 bytes) ++ specifier`, so on the wire its length is always
    /// `> 32`, which distinguishes it from a plain address. `len` is the total
    /// used length (`33..=TAGGED_BUF_LEN`).
    B256Tagged {
        bytes: [u8; TAGGED_BUF_LEN],
        len: u8,
    },
}

#[cfg(feature = "utoipa")]
impl utoipa::PartialSchema for Address {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        use utoipa::openapi::schema::{ObjectBuilder, SchemaType, Type};
        ObjectBuilder::new()
            .schema_type(SchemaType::Type(Type::String))
            .examples([
                "0x0000000000000000000000000000000000000001".to_string(),
                "0x0000000000000000000000000000000000000000000000000000000000000001".to_string(),
                "0x0000000000000000000000000000000000000000000000000000000000000002::sui::SUI"
                    .to_string(),
            ])
            .build()
            .into()
    }
}

#[cfg(feature = "utoipa")]
impl utoipa::ToSchema for Address {}

impl Address {
    pub const ZERO_B160: Self = Self::B160(B160Address::ZERO);
    pub const ZERO_B256: Self = Self::B256(B256Address::ZERO);

    pub fn is_zero(&self) -> bool {
        match self {
            Self::B160(value) => value.is_zero(),
            Self::B256(value) => value.is_zero(),
            Self::B256Tagged { bytes, .. } => bytes[..32].iter().all(|byte| *byte == 0),
        }
    }

    pub fn random() -> Self {
        Self::B160(B160Address::random())
    }

    pub fn as_b160(&self) -> anyhow::Result<B160Address> {
        match self {
            Self::B160(address) => Ok(*address),
            _ => anyhow::bail!("Not a B160 address"),
        }
    }

    pub fn as_b256(&self) -> anyhow::Result<B256Address> {
        match self {
            Self::B160(address) => Ok(address.0.0.as_slice().try_into()?),
            Self::B256(address) => Ok(*address),
            Self::B256Tagged { bytes, .. } => {
                let package: [u8; 32] = bytes[..32].try_into().unwrap();
                Ok(B256Address(package.into()))
            }
        }
    }

    pub fn as_slice(&self) -> &[u8] {
        match self {
            Self::B160(address) => address.as_slice(),
            Self::B256(address) => address.as_slice(),
            Self::B256Tagged { bytes, len } => &bytes[..*len as usize],
        }
    }

    pub fn to_base58(&self) -> String {
        bs58::encode(self.as_slice()).into_string()
    }

    fn from_tagged_bytes(value: &[u8]) -> Self {
        let mut bytes = [0u8; TAGGED_BUF_LEN];
        bytes[..value.len()].copy_from_slice(value);
        Self::B256Tagged {
            bytes,
            len: value.len() as u8,
        }
    }

    fn tagged_hex(bytes: &[u8], len: u8, upper: bool, prefix: bool) -> String {
        let package = if upper {
            alloy::hex::encode_upper(&bytes[..32])
        } else {
            alloy::hex::encode(&bytes[..32])
        };
        let specifier = String::from_utf8_lossy(&bytes[32..len as usize]);
        if prefix {
            format!("0x{package}::{specifier}")
        } else {
            format!("{package}::{specifier}")
        }
    }
}

impl Serialize for Address {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.encode_hex_with_prefix())
    }
}

impl<'de> Deserialize<'de> for Address {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

impl ToHexExt for Address {
    fn encode_hex(&self) -> String {
        match self {
            Self::B160(value) => value.encode_hex(),
            Self::B256(value) => value.encode_hex(),
            Self::B256Tagged { bytes, len } => Self::tagged_hex(bytes, *len, false, false),
        }
    }

    fn encode_hex_with_prefix(&self) -> String {
        match self {
            Self::B160(value) => value.encode_hex_with_prefix(),
            Self::B256(value) => value.encode_hex_with_prefix(),
            Self::B256Tagged { bytes, len } => Self::tagged_hex(bytes, *len, false, true),
        }
    }

    fn encode_hex_upper(&self) -> String {
        match self {
            Self::B160(value) => value.encode_hex_upper(),
            Self::B256(value) => value.encode_hex_upper(),
            Self::B256Tagged { bytes, len } => Self::tagged_hex(bytes, *len, true, false),
        }
    }

    fn encode_hex_upper_with_prefix(&self) -> String {
        match self {
            Self::B160(value) => value.encode_hex_upper_with_prefix(),
            Self::B256(value) => value.encode_hex_upper_with_prefix(),
            Self::B256Tagged { bytes, len } => Self::tagged_hex(bytes, *len, true, true),
        }
    }
}

impl From<B160Address> for Address {
    fn from(value: B160Address) -> Self {
        Self::B160(value)
    }
}

impl From<FixedBytes<20>> for Address {
    fn from(value: FixedBytes<20>) -> Self {
        Self::B160(B160Address(value))
    }
}

impl From<hypersync_format::Address> for Address {
    fn from(value: hypersync_format::Address) -> Self {
        let b160: [u8; 20] = value.as_slice().try_into().unwrap();
        Self::B160(B160Address(b160.into()))
    }
}

impl From<&hypersync_format::Address> for Address {
    fn from(value: &hypersync_format::Address) -> Self {
        let b160: [u8; 20] = value.as_slice().try_into().unwrap();
        Self::B160(B160Address(b160.into()))
    }
}

impl From<AmmPoolId> for Address {
    fn from(value: AmmPoolId) -> Address {
        value.0
    }
}

impl From<[u8; 32]> for Address {
    fn from(value: [u8; 32]) -> Address {
        Self::B256(value.into())
    }
}

#[derive(Error, Debug)]
pub enum AddressTryIntoHypersyncFormatError {
    #[error("Tried to convert a non 160 bit address to HyperSync format")]
    B160Required,
    #[error("Invalid hex provided: cannot convert to address")]
    Invalid,
}

impl TryInto<hypersync_format::Address> for &Address {
    type Error = AddressTryIntoHypersyncFormatError;

    fn try_into(self) -> Result<hypersync_format::Address, Self::Error> {
        Ok(self
            .as_b160()
            .map_err(|_| AddressTryIntoHypersyncFormatError::B160Required)?
            .0
            .0
            .into())
    }
}

impl From<B256> for Address {
    fn from(value: B256) -> Self {
        Self::B256(B256Address(value))
    }
}

#[derive(Error, Debug)]
pub enum AddressTryFromBytesError {
    #[error("{0} bytes provided, expected a maximum of {TAGGED_BUF_LEN}")]
    TooLong(usize),
    #[error("Invalid hex provided: cannot convert to address")]
    Invalid,
}

impl TryFrom<&[u8]> for Address {
    type Error = AddressTryFromBytesError;

    fn try_from(value: &[u8]) -> Result<Self, AddressTryFromBytesError> {
        let value_len = value.len();
        if value_len == 20 {
            let b160: [u8; 20] = value.try_into().unwrap();
            Ok(Self::B160(B160Address(b160.into())))
        } else if value_len <= 32 {
            let start_index = 32 - value_len;
            let mut b256 = [0u8; 32];
            b256[start_index..].copy_from_slice(value);
            Ok(Self::B256(B256Address(b256.into())))
        } else if value_len <= TAGGED_BUF_LEN {
            Ok(Self::from_tagged_bytes(value))
        } else {
            Err(AddressTryFromBytesError::TooLong(value_len))
        }
    }
}

impl From<Address> for Bytes {
    fn from(value: Address) -> Self {
        match value {
            Address::B160(value) => value.0.into(),
            Address::B256(value) => value.0.into(),
            Address::B256Tagged { .. } => Bytes::copy_from_slice(value.as_slice()),
        }
    }
}

#[derive(Error, Debug)]
pub enum AddressFromHexError {
    #[error("Invalid hex provided: cannot convert to address")]
    Invalid(#[from] AddressTryFromBytesError),
    #[error("Cannot convert provided hex to hex string")]
    Utf8Decode(#[from] Utf8Error),
    #[error("Cannot convert provided hex string to address")]
    FromStr(#[from] AddressFromStrError),
}

impl FromHex for Address {
    type Error = AddressFromHexError;

    fn from_hex<T: AsRef<[u8]>>(hex: T) -> Result<Self, Self::Error> {
        if let Ok(address) = B160Address::from_hex(&hex) {
            Ok(Self::B160(address))
        } else if let Ok(b256) = B256Address::from_hex(&hex) {
            Ok(Self::B256(b256))
        } else {
            Ok(str::from_utf8(hex.as_ref())?.parse()?)
        }
    }
}

#[derive(Error, Debug)]
pub enum AddressFromStrError {
    #[error("Invalid hex value provided: cannot convert to bytes")]
    Parse(#[from] FromHexError),
    #[error("Invalid hex value provided: cannot convert to address")]
    InvalidHex(#[from] AddressTryFromBytesError),
    #[error("Empty type specifier")]
    EmptySpecifier,
    #[error("Type specifier of {0} bytes exceeds the maximum of {SPECIFIER_MAX_LEN}")]
    SpecifierTooLong(usize),
    #[error("Invalid format provided: cannot convert to address from neither hex nor base58")]
    InvalidFormat,
}

impl FromStr for Address {
    type Err = AddressFromStrError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some((package, specifier)) = s.split_once("::") {
            let mut package_hex = package.strip_prefix("0x").unwrap_or(package).to_string();
            if !package_hex.len().is_multiple_of(2) {
                package_hex.insert(0, '0');
            }
            let package_bytes = Vec::from_hex(package_hex)?;
            if package_bytes.len() > 32 {
                return Err(AddressTryFromBytesError::TooLong(package_bytes.len()).into());
            }
            let specifier = specifier.as_bytes();
            if specifier.is_empty() {
                return Err(AddressFromStrError::EmptySpecifier);
            }
            if specifier.len() > SPECIFIER_MAX_LEN {
                return Err(AddressFromStrError::SpecifierTooLong(specifier.len()));
            }
            let mut bytes = [0u8; TAGGED_BUF_LEN];
            bytes[32 - package_bytes.len()..32].copy_from_slice(&package_bytes);
            bytes[32..32 + specifier.len()].copy_from_slice(specifier);
            return Ok(Self::B256Tagged {
                bytes,
                len: (32 + specifier.len()) as u8,
            });
        }

        let normalized = if let Some(stripped) = s.strip_prefix("0x") {
            Some(stripped)
        } else if let Some(stripped) = s.strip_prefix("\\x") {
            Some(stripped)
        } else {
            s.strip_prefix(r"\x")
        };

        if let Some(hex) = normalized {
            let mut hex = hex.to_string();
            if !hex.len().is_multiple_of(2) {
                hex.insert(0, '0');
            }
            let bytes = Vec::from_hex(hex)?;
            return Ok(bytes.as_slice().try_into()?);
        }

        if let Ok(decoded) = bs58::decode(s).into_vec() {
            return Ok(decoded.as_slice().try_into()?);
        }

        Err(AddressFromStrError::InvalidFormat)
    }
}

impl Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::B160(value) => write!(f, "{value}"),
            Self::B256(value) => write!(f, "{value}"),
            Self::B256Tagged { bytes, len } => {
                write!(
                    f,
                    "{}::{}",
                    alloy::hex::encode_prefixed(&bytes[..32]),
                    String::from_utf8_lossy(&bytes[32..*len as usize])
                )
            }
        }
    }
}

#[derive(Error, Debug)]
pub enum AddressFromSql {
    #[error(
        "Invalid bytes length {0} for address, expected 20, 32 or a tagged 33..={TAGGED_BUF_LEN}"
    )]
    InvalidBytesLength(usize),
}

impl<'a> FromSql<'a> for Address {
    fn from_sql(
        ty: &tokio_postgres::types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        let bytes = <Vec<u8> as FromSql>::from_sql(ty, raw)?;
        match bytes.len() {
            20 => Ok(Self::B160(B160Address(bytes[..20].try_into().unwrap()))),
            32 => Ok(Self::B256(bytes[..32].try_into().unwrap())),
            33..=TAGGED_BUF_LEN => Ok(Self::from_tagged_bytes(&bytes)),
            length => Err(AddressFromSql::InvalidBytesLength(length).into()),
        }
    }

    tokio_postgres::types::accepts!(BYTEA);
}

impl ToSql for Address {
    fn to_sql(
        &self,
        ty: &tokio_postgres::types::Type,
        out: &mut alloy::primitives::bytes::BytesMut,
    ) -> Result<tokio_postgres::types::IsNull, Box<dyn std::error::Error + Sync + Send>>
    where
        Self: Sized,
    {
        match self {
            Self::B160(value) => value.to_sql(ty, out),
            Self::B256(value) => value.to_sql(ty, out),
            Self::B256Tagged { .. } => {
                out.extend_from_slice(self.as_slice());
                Ok(tokio_postgres::types::IsNull::No)
            }
        }
    }

    tokio_postgres::types::accepts!(BYTEA);

    tokio_postgres::types::to_sql_checked!();
}

#[cfg(feature = "diesel")]
impl diesel::serialize::ToSql<diesel::sql_types::Bytea, diesel::pg::Pg> for Address {
    fn to_sql<'b>(
        &'b self,
        out: &mut diesel::serialize::Output<'b, '_, diesel::pg::Pg>,
    ) -> diesel::serialize::Result {
        <[u8] as diesel::serialize::ToSql<diesel::sql_types::Bytea, diesel::pg::Pg>>::to_sql(
            self.as_slice(),
            &mut out.reborrow(),
        )
    }
}

#[cfg(feature = "diesel")]
impl diesel::deserialize::FromSql<diesel::sql_types::Bytea, diesel::pg::Pg> for Address {
    fn from_sql(value: diesel::pg::PgValue<'_>) -> diesel::deserialize::Result<Self> {
        let bytes =
            <Vec<u8> as diesel::deserialize::FromSql<diesel::sql_types::Bytea, diesel::pg::Pg>>::from_sql(value)?;
        Ok(Address::try_from(bytes.as_slice())?)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_from_hex() {
        assert_eq!(
            Address::from_hex("0xa").unwrap(),
            "0x000000000000000000000000000000000000000000000000000000000000000a"
                .parse::<Address>()
                .unwrap()
        );
    }

    #[test]
    fn test_from_str_hex_no_prefix() {
        assert!(
            "000000000000000000000000000000000000000a"
                .parse::<Address>()
                .is_err()
        );
    }

    #[test]
    fn test_from_str_base58() {
        let parsed: Address = "CjVurumkimPq7vubn7zDtgZUoeNzF8ZF3oo8zJzcWykx"
            .parse()
            .unwrap();
        assert_eq!(
            parsed,
            "0xae53a3f010e832cc4d11ac32cbe8edaea6e97749a4ed0c30468e189c594515ed"
                .parse::<Address>()
                .unwrap()
        );
    }

    #[test]
    fn test_tagged_round_trip() {
        let tag = "0x0000000000000000000000000000000000000000000000000000000000000002::sui::SUI";
        let parsed: Address = tag.parse().unwrap();
        assert!(matches!(parsed, Address::B256Tagged { .. }));
        assert_eq!(parsed.to_string(), tag);

        let bytes = parsed.as_slice().to_vec();
        assert!(bytes.len() > 32);
        let from_bytes: Address = bytes.as_slice().try_into().unwrap();
        assert_eq!(parsed, from_bytes);
    }

    #[test]
    fn test_tagged_short_package() {
        let parsed: Address = "0x2::sui::SUI".parse().unwrap();
        assert_eq!(
            parsed.to_string(),
            "0x0000000000000000000000000000000000000000000000000000000000000002::sui::SUI"
        );
    }

    #[test]
    fn test_tagged_bare_hex_package() {
        // Sui's canonical type tag omits the `0x` package prefix
        let bare: Address =
            "0000000000000000000000000000000000000000000000000000000000000002::sui::SUI"
                .parse()
                .unwrap();
        let prefixed: Address = "0x2::sui::SUI".parse().unwrap();
        assert_eq!(bare, prefixed);
    }

    #[test]
    fn test_b160_serialize_unchanged() {
        let inner: alloy::primitives::Address =
            "0xae53a3f010e832cc4d11ac32cbe8edaea6e97749".parse().unwrap();
        let addr = Address::B160(inner);
        let addr_json = serde_json::to_string(&addr).unwrap();
        let inner_json = serde_json::to_string(&inner).unwrap();
        assert_eq!(addr_json, inner_json, "Address::B160 serialize must match inner alloy Address");
    }
}
