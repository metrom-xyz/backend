use std::{collections::HashMap, net::IpAddr, sync::Arc};

use alloy::primitives::{Address, B256, I256, U256};
use metrom_commons::{
    subgraphs::{SerdeI256, SerdeU256},
    types::amm::Amm,
};
use metrom_resolver_client::{AmmPoolWithTvl, ResolverClient, Token};
use serde::{Deserialize, Serialize};
use utoipa::{
    openapi::{schema::SchemaType, Object, RefOr, Schema, Type},
    PartialSchema, ToSchema,
};

pub const B256_PATTERN: &str = "^0x[a-fA-F0-9]{64}$";
pub const ADDRESS_PATTERN: &str = "^0x[a-fA-F0-9]{40}$";
pub const U256_PATTERN: &str = "^[0-9]+$";
pub const I256_PATTERN: &str = "^-?[0-9]+$";

use crate::{
    db::Db,
    subgraph::{
        concentrated_liquidity_amm::ConcentratedLiquidityAmmSubgraphClient,
        metrom::MetromSubgraphClient,
    },
};

pub struct ChainContext {
    pub pools_minimum_usd_tvl: f64,
    pub metrom_subgraph_client: Arc<MetromSubgraphClient>,
    pub concentrated_liquidity_amm_subgraph_clients:
        Arc<HashMap<String, ConcentratedLiquidityAmmSubgraphClient>>,
}

pub struct CallContext {
    pub db: Arc<Db>,
    pub resolver: Arc<ResolverClient>,
    pub chain_context: HashMap<i32, ChainContext>,
}

#[derive(Debug, Deserialize)]
pub struct DbConfig {
    pub connection_string: String,
    pub ca_certificate_path: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ApiConfig {
    pub host: IpAddr,
    pub port: u16,
}

#[derive(Debug, Deserialize)]
pub struct ChainConfig {
    pub pools_minimum_usd_tvl: f64,
    pub metrom_subgraph_url: String,
    pub concentrated_liquidity_dexes: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct Config {
    pub db: DbConfig,
    pub resolver_endpoint: String,
    pub api: ApiConfig,
    pub chains: HashMap<i32, ChainConfig>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TokenWithAddress {
    pub address: UtoipaAddress,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
}

impl From<(Address, Token)> for TokenWithAddress {
    fn from((address, token): (Address, Token)) -> Self {
        TokenWithAddress {
            address: address.into(),
            decimals: token.decimals,
            symbol: token.symbol,
            name: token.name,
        }
    }
}

impl From<metrom_resolver_client::TokenWithAddress> for TokenWithAddress {
    fn from(token: metrom_resolver_client::TokenWithAddress) -> Self {
        Self {
            address: token.address.into(),
            decimals: token.decimals,
            symbol: token.symbol,
            name: token.name,
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PricedToken {
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub usd_price: f64,
}

impl From<metrom_resolver_client::PricedToken> for PricedToken {
    fn from(token: metrom_resolver_client::PricedToken) -> Self {
        Self {
            decimals: token.decimals,
            symbol: token.symbol,
            name: token.name,
            usd_price: token.usd_price,
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PricedTokenWithAddress {
    pub address: UtoipaAddress,
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub usd_price: f64,
}

impl From<(Address, metrom_resolver_client::PricedToken)> for PricedTokenWithAddress {
    fn from((address, token): (Address, metrom_resolver_client::PricedToken)) -> Self {
        PricedTokenWithAddress {
            address: address.into(),
            decimals: token.decimals,
            symbol: token.symbol,
            name: token.name,
            usd_price: token.usd_price,
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AmmPoolWithTvlAndAddress {
    pub address: UtoipaAddress,
    pub dex: String,
    pub amm: Amm,
    pub tokens: Vec<TokenWithAddress>,
    pub usd_tvl: f64,
    pub fee: Option<f64>,
}

impl From<(Address, AmmPoolWithTvl)> for AmmPoolWithTvlAndAddress {
    fn from((address, pool): (Address, AmmPoolWithTvl)) -> Self {
        Self {
            address: address.into(),
            dex: pool.dex,
            amm: pool.amm,
            tokens: pool.tokens.into_iter().map(|token| token.into()).collect(),
            usd_tvl: pool.usd_tvl,
            fee: pool.fee,
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LiquityBrandWithDebt {
    pub brand: String,
    pub usd_debt: f64,
}

impl From<(String, f64)> for LiquityBrandWithDebt {
    fn from((brand, debt): (String, f64)) -> Self {
        Self {
            brand,
            usd_debt: debt,
        }
    }
}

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
            .description(Some("An 32-bytes hexadecimal string"))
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
