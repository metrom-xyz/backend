pub mod amms;
pub mod blocks;
pub mod gmx_v1;
pub mod liquity_v2;
pub mod metrom;

use std::str::FromStr;

use alloy::{
    hex::{FromHex, ToHexExt},
    primitives::{Address, B256, Bytes, I256, U256},
};
use anyhow::Context;

use crate::types::amm_pool_id::AmmPoolId;

#[derive(Debug)]
struct SortableUpdate<U> {
    pub id: U256,
    pub update: U,
}

impl<U> SortableUpdate<U> {
    pub fn new(subgraph_id: Bytes, update: U) -> anyhow::Result<Self> {
        Ok(Self {
            id: U256::try_from_be_slice(&subgraph_id.0)
                .with_context(|| format!("Could not convert bytes {subgraph_id} to U256"))?,
            update,
        })
    }
}

#[cynic::schema("uniswap-v3-amm-subgraph")]
pub mod uniswap_v3_amm_subgraph_schema {}

#[cynic::schema("algebra-integral-amm-subgraph")]
pub mod algebra_integral_amm_subgraph_schema {}

#[cynic::schema("croc-amm-subgraph")]
pub mod croc_amm_subgraph_schema {}

#[cynic::schema("curve-amm-subgraph")]
pub mod curve_amm_subgraph_schema {}

#[cynic::schema("carbon-amm-subgraph")]
pub mod carbon_amm_subgraph_schema {}

#[cynic::schema("nuri-amm-subgraph")]
pub mod nuri_amm_subgraph_schema {}

#[cynic::schema("velodrome-amm-subgraph")]
pub mod velodrome_amm_subgraph_schema {}

#[cynic::schema("liquity-v2-subgraph")]
pub mod liquity_v2_subgraph_schema {}

#[cynic::schema("blocks-subgraph")]
pub mod blocks_subgraph_schema {}

#[cynic::schema("metrom-subgraph")]
pub mod metrom_subgraph_schema {}

#[cynic::schema("gmx-v1-subgraph")]
pub mod gmx_v1_subgraph_schema {}

macro_rules! impl_serde_type {
    (name: $name:ident, inner_type: $type:ty, ser: $ser:expr, de: $de:expr, derives: $( $derive:ident ),*) => {
        #[derive($($derive,)*)]
        pub struct $name(pub $type);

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
    derives: Debug, Clone, Copy
}
impl_serde_type! {
    name: SerdeB256,
    inner_type: B256,
    ser: B256::encode_hex_with_prefix,
    de: B256::from_hex,
    derives: Debug, Clone, Copy
}
impl_serde_type! {
    name: SerdeAmmPoolId,
    inner_type: AmmPoolId,
    ser: AmmPoolId::encode_hex_with_prefix,
    de: AmmPoolId::from_hex,
    derives: Debug, Clone, Copy
}

// dynamic bytes
impl_serde_type! {
    name: SerdeBytes,
    inner_type: Bytes,
    ser: Bytes::encode_hex_with_prefix,
    de: Bytes::from_hex,
    derives: Debug, Clone
}

// integers
impl_serde_type! {
    name: SerdeU256,
    inner_type: U256,
    ser: U256::to_string,
    de: |value| U256::from_str_radix(value, 10),
    derives: Debug, Clone, Copy
}
impl_serde_type! {
    name: SerdeI256,
    inner_type: I256,
    ser: I256::to_string,
    de: I256::from_dec_str,
    derives: Debug, Clone, Copy
}

// decimals
impl_serde_type! {
    name: SerdeF64,
    inner_type: f64,
    ser: f64::to_string,
    de: <f64 as FromStr>::from_str,
    derives: Debug, Clone, Copy
}

#[macro_export]
macro_rules! impl_subgraph_scalars {
    ($($mod:ident),*) => {
        $(
            cynic::impl_scalar!(SerdeBytes, $mod::Bytes);
            cynic::impl_scalar!(SerdeB256, $mod::Bytes);
            cynic::impl_scalar!(SerdeAddress, $mod::Bytes);
            cynic::impl_scalar!(SerdeAmmPoolId, $mod::Bytes);
            cynic::impl_scalar!(SerdeU256, $mod::BigInt);
            cynic::impl_scalar!(SerdeI256, $mod::BigInt);
            cynic::impl_scalar!(SerdeF64, $mod::BigDecimal);
        )*
    };
}

impl_subgraph_scalars!(uniswap_v3_amm_subgraph_schema);
impl_subgraph_scalars!(algebra_integral_amm_subgraph_schema);
impl_subgraph_scalars!(croc_amm_subgraph_schema);
impl_subgraph_scalars!(curve_amm_subgraph_schema);
impl_subgraph_scalars!(carbon_amm_subgraph_schema);
impl_subgraph_scalars!(nuri_amm_subgraph_schema);
impl_subgraph_scalars!(velodrome_amm_subgraph_schema);
impl_subgraph_scalars!(liquity_v2_subgraph_schema);
impl_subgraph_scalars!(blocks_subgraph_schema);
impl_subgraph_scalars!(metrom_subgraph_schema);
impl_subgraph_scalars!(gmx_v1_subgraph_schema);
