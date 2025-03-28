use alloy::primitives::{Address, B256, I256, U256};
use serde::{Deserialize, Serialize};
use utoipa::{
    openapi::{schema::SchemaType, Object, RefOr, Schema, Type},
    PartialSchema, ToSchema,
};

use crate::{
    subgraphs::{SerdeI256, SerdeU256},
    types::amm_pool_id::AmmPoolId,
};

const B256_PATTERN: &str = "^0x[a-fA-F0-9]{64}$";
const ADDRESS_PATTERN: &str = "^0x[a-fA-F0-9]{40}$";
const BYTES_PATTERN: &str = "^0x[a-fA-F0-9]+$";
const U256_PATTERN: &str = "^[0-9]+$";
const I256_PATTERN: &str = "^-?[0-9]+$";

#[derive(Serialize)]
pub struct UtoipaB256(pub B256);

impl From<B256> for UtoipaB256 {
    fn from(value: B256) -> Self {
        Self(value)
    }
}

impl PartialSchema for UtoipaB256 {
    fn schema() -> RefOr<Schema> {
        Object::builder()
            .schema_type(SchemaType::Type(Type::String))
            .pattern(Some(B256_PATTERN))
            .description(Some("A 32-bytes hexadecimal string"))
            .examples(["0x0000000000000000000000000000000000000000000000000000000000000000"])
            .into()
    }
}

impl ToSchema for UtoipaB256 {
    fn name() -> std::borrow::Cow<'static, str> {
        "32-byte hex".into()
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct UtoipaAddress(pub Address);

impl From<Address> for UtoipaAddress {
    fn from(value: Address) -> Self {
        Self(value)
    }
}

impl PartialSchema for UtoipaAddress {
    fn schema() -> RefOr<Schema> {
        Object::builder()
            .schema_type(SchemaType::Type(Type::String))
            .pattern(Some(ADDRESS_PATTERN))
            .description(Some("An Ethereum address"))
            .examples(["0x0000000000000000000000000000000000000000"])
            .into()
    }
}

impl ToSchema for UtoipaAddress {
    fn name() -> std::borrow::Cow<'static, str> {
        "Ethereum address".into()
    }
}

#[derive(Serialize)]
pub struct UtoipaU256(pub SerdeU256);

impl From<U256> for UtoipaU256 {
    fn from(value: U256) -> Self {
        Self(SerdeU256(value))
    }
}

impl PartialSchema for UtoipaU256 {
    fn schema() -> RefOr<Schema> {
        Object::builder()
            .schema_type(SchemaType::Type(Type::String))
            .pattern(Some(U256_PATTERN))
            .description(Some("An unsigned 256 bit integer"))
            .examples(["0"])
            .into()
    }
}

impl ToSchema for UtoipaU256 {
    fn name() -> std::borrow::Cow<'static, str> {
        "Unsigned 256-bit integer".into()
    }
}

#[derive(Serialize)]
pub struct UtoipaI256(pub SerdeI256);

impl From<I256> for UtoipaI256 {
    fn from(value: I256) -> Self {
        Self(SerdeI256(value))
    }
}

impl PartialSchema for UtoipaI256 {
    fn schema() -> RefOr<Schema> {
        Object::builder()
            .schema_type(SchemaType::Type(Type::String))
            .pattern(Some(I256_PATTERN))
            .description(Some("A signed 256 bit integer"))
            .examples(["-10"])
            .into()
    }
}

impl ToSchema for UtoipaI256 {
    fn name() -> std::borrow::Cow<'static, str> {
        "Signed 256-bit integer".into()
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct UtoipaAmmPoolId(pub AmmPoolId);

impl From<AmmPoolId> for UtoipaAmmPoolId {
    fn from(value: AmmPoolId) -> Self {
        Self(value)
    }
}

impl PartialSchema for UtoipaAmmPoolId {
    fn schema() -> RefOr<Schema> {
        Object::builder()
            .schema_type(SchemaType::Type(Type::String))
            .pattern(Some(BYTES_PATTERN))
            .description(Some("A pool id"))
            .examples([
                "0x0000000000000000000000000000000000000000",
                "0x0000000000000000000000000000000000000000000000000000000000000000",
            ])
            .into()
    }
}

impl ToSchema for UtoipaAmmPoolId {
    fn name() -> std::borrow::Cow<'static, str> {
        "Pool id".into()
    }
}
