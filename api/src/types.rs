use std::{collections::HashMap, net::IpAddr, sync::Arc};

use alloy::primitives::{Address, B256, I256, U256};
use metrom_commons::{
    subgraphs::{
        amms::ConcentratedAmmSubgraphClient, metrom::MetromSubgraphClient, SerdeI256, SerdeU256,
    },
    types::{amm::Amm, amm_pool_id::AmmPoolId},
};
use metrom_resolver_client::{
    AmmPool as ResolverAmmPool, AmmPoolWithTvl as ResolverAmmPoolWithTvl, ResolverClient,
};
use serde::{Deserialize, Serialize};
use utoipa::{
    openapi::{schema::SchemaType, Object, RefOr, Schema, Type},
    PartialSchema, ToSchema,
};

pub const B256_PATTERN: &str = "^0x[a-fA-F0-9]{64}$";
pub const ADDRESS_PATTERN: &str = "^0x[a-fA-F0-9]{40}$";
pub const U256_PATTERN: &str = "^[0-9]+$";
pub const I256_PATTERN: &str = "^-?[0-9]+$";

use crate::db::Db;

pub struct ChainContext {
    pub chain_id: i32,
    pub pools_minimum_usd_tvl: f64,
    pub metrom_subgraph_client: Arc<MetromSubgraphClient>,
    pub concentrated_amm_subgraph_clients:
        Arc<HashMap<String, Box<dyn ConcentratedAmmSubgraphClient>>>,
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
pub struct ConcentratedLiquidityDex {
    pub amm: Amm,
    pub subgraph_url: String,
}

#[derive(Debug, Deserialize)]
pub struct ChainConfig {
    pub pools_minimum_usd_tvl: f64,
    pub metrom_subgraph_url: String,
    pub concentrated_liquidity_dexes: HashMap<String, ConcentratedLiquidityDex>,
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
pub struct Token {
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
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
pub struct AmmPoolWithTvlAndId {
    pub id: UtoipaAmmPoolId,
    pub dex: String,
    pub amm: Amm,
    pub tokens: Vec<UtoipaAddress>,
    pub usd_tvl: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fee: Option<f64>,
}

impl From<(AmmPoolId, ResolverAmmPoolWithTvl)> for AmmPoolWithTvlAndId {
    fn from((id, pool): (AmmPoolId, ResolverAmmPoolWithTvl)) -> Self {
        Self {
            id: id.into(),
            dex: pool.dex,
            amm: pool.amm,
            tokens: pool
                .tokens
                .into_iter()
                .map(|token| token.address.into())
                .collect(),
            usd_tvl: pool.usd_tvl,
            fee: pool.fee,
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AmmPool {
    pub dex: String,
    pub amm: Amm,
    pub tokens: Vec<UtoipaAddress>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usd_tvl: Option<f64>,
    pub fee: Option<f64>,
}

impl From<ResolverAmmPoolWithTvl> for AmmPool {
    fn from(pool: ResolverAmmPoolWithTvl) -> Self {
        Self {
            dex: pool.dex,
            amm: pool.amm,
            tokens: pool
                .tokens
                .into_iter()
                .map(|token| token.address.into())
                .collect(),
            usd_tvl: Some(pool.usd_tvl),
            fee: pool.fee,
        }
    }
}

impl From<ResolverAmmPool> for AmmPool {
    fn from(pool: ResolverAmmPool) -> Self {
        Self {
            dex: pool.dex,
            amm: pool.amm,
            tokens: pool
                .tokens
                .into_iter()
                .map(|token| token.address.into())
                .collect(),
            usd_tvl: None,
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

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LiquityV2CollateralWithAddress {
    pub address: UtoipaAddress,
    pub tvl: UtoipaU256,
    pub usd_tvl: f64,
    pub minted_debt: f64,
    pub stability_pool_debt: f64,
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
            .pattern(Some(ADDRESS_PATTERN))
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
