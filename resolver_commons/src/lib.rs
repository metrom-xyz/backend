use std::{collections::HashMap, fmt};

use alloy::primitives::{B256, B512, I256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address, amm::Amm, amm_pool_liquidity_type::AmmPoolLiquidityType,
    campaign_target::CampaignTarget, distributable::Distributable, specification::Specification,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

// reexport this stuff
pub use metrom_chain_adapter_commons::Token;

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
/// A token metadata with address representation
pub struct TokenWithAddress {
    /// The token address
    pub address: Address,
    #[cfg_attr(feature = "utoipa", schema(example = 18))]
    /// Number of decimals the token uses
    pub decimals: i32,
    #[cfg_attr(feature = "utoipa", schema(example = "Foo"))]
    /// The symbol of the token
    pub symbol: String,
    #[cfg_attr(feature = "utoipa", schema(example = "Foobar"))]
    /// The name of the token
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Optional details describing what this token represents
    /// (e.g. an AMM pool LP token). Absent for plain ERC20s.
    pub details: Option<TokenDetails>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "type", rename_all = "kebab-case")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub enum TokenDetails {
    Lp(Box<LpTokenDetails>),
    Protocol(ProtocolTokenDetails),
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct LpTokenDetails {
    /// Metrom-internal dex slug (e.g. `uniswap-v2`).
    pub dex: String,
    /// On-chain address of the pool's base token.
    pub base_token_address: Address,
    /// On-chain symbol of the pool's base token.
    pub base_token_symbol: String,
    /// On-chain address of the pool's quote token.
    pub quote_token_address: Address,
    /// On-chain symbol of the pool's quote token.
    pub quote_token_symbol: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct ProtocolTokenDetails {
    /// Manually-curated protocol slug for the token (e.g. `uniswap`
    /// for UNI).
    pub slug: String,
}

#[derive(Serialize, Deserialize, Copy, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct AddressClassification {
    /// True if the address has on-chain code (smart contract).
    pub is_contract: bool,
    /// True if the address is a known multisig (e.g. Safe). Implies `is_contract`.
    pub is_multisig: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct Erc4626Vault {
    /// The vault's share token address.
    pub address: Address,
    /// The vault's name.
    pub name: String,
    /// The vault's symbol.
    pub symbol: String,
    /// The underlying asset address.
    pub asset: Address,
    /// Decimals of the underlying asset.
    pub asset_decimals: u8,
    #[cfg_attr(feature = "utoipa", schema(value_type = String, example = "100288918"))]
    /// Total assets currently held by the vault, in underlying units.
    pub total_assets: U256,
    /// USD value of the vault's total assets.
    pub usd_tvl: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct PricedToken {
    /// Number of decimals the token uses
    pub decimals: i32,
    /// The symbol of the token
    pub symbol: String,
    /// The name of the token
    pub name: String,
    /// The USD price of the token
    pub usd_price: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Optional details describing what this token represents
    /// (e.g. an AMM pool LP token). Absent for plain ERC20s.
    pub details: Option<TokenDetails>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct PricedTokenWithTotalSupply {
    /// Number of decimals the token uses
    pub decimals: i32,
    /// The symbol of the token
    pub symbol: String,
    /// The name of the token
    pub name: String,
    /// The USD price of the token
    pub usd_price: f64,
    #[cfg_attr(feature = "utoipa", schema(value_type = String, example = "100288918"))]
    /// The total supply of the token
    pub total_supply: U256,
    /// The USD total supply of the token
    pub usd_total_supply: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// Optional details describing what this token represents
    /// (e.g. an AMM pool LP token). Absent for plain ERC20s.
    pub details: Option<TokenDetails>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "utoipa", derive(utoipa::ToSchema))]
pub struct AmmPool {
    #[cfg_attr(feature = "utoipa", schema(example = "uniswap-v3"))]
    /// The pool's dex
    pub dex: String,
    #[cfg_attr(feature = "utoipa", schema(example = "uniswap-v3"))]
    /// The pool's AMM
    pub amm: Amm,
    #[cfg_attr(feature = "utoipa", schema(example = "concentrated"))]
    /// The pool's liquidity type
    pub liquidity_type: AmmPoolLiquidityType,
    /// The pool's tokens
    pub tokens: Vec<TokenWithAddress>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The pool's fee
    pub fee: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The pool's USD TVL
    pub usd_tvl: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "utoipa", schema(value_type = String, example = "100288918"))]
    /// The pool's liquidity
    pub liquidity: Option<U256>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LiquityV2Collateral {
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub tvl: U256,
    pub usd_tvl: f64,
    pub usd_price: f64,
    pub minted_debt: f64,
    pub stability_pool_debt: f64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GmxV1Collateral {
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub tvl: U256,
    pub usd_tvl: f64,
    pub usd_price: f64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct AaveV3Collateral {
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub supply: U256,
    pub usd_supply: f64,
    pub debt: U256,
    pub usd_debt: f64,
    pub usd_price: f64,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct OdysseyStrategyAsset {
    pub decimals: i32,
    pub symbol: String,
    pub name: String,
    pub usd_price: f64,
    pub total_deposited: U256,
    pub usd_total_deposited: f64,
    pub total_allocated: U256,
    pub usd_total_allocated: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AaveV3UsdNetSupplySelector {
    pub address: Address,
    pub blacklisted_cross_borrow_collaterals: Vec<Address>,
}

impl Serialize for AaveV3UsdNetSupplySelector {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&format!(
            "{}:{}",
            self.address,
            self.blacklisted_cross_borrow_collaterals
                .iter()
                .copied()
                .map(|address| address.to_string())
                .collect::<Vec<String>>()
                .join(",")
        ))
    }
}

impl<'de> Deserialize<'de> for AaveV3UsdNetSupplySelector {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        let parts: Vec<&str> = s.split(':').collect();
        if parts.len() != 2 {
            return Err(serde::de::Error::custom(
                "invalid aave v3 usd net supply selector format",
            ));
        }
        let address = parts[0]
            .parse::<Address>()
            .map_err(serde::de::Error::custom)?;
        let mut blacklisted_cross_borrow_collaterals: Vec<Address> = vec![];
        for part in parts[1]
            .parse::<String>()
            .map_err(serde::de::Error::custom)?
            .split(",")
        {
            if !part.is_empty() {
                blacklisted_cross_borrow_collaterals
                    .push(part.parse().map_err(serde::de::Error::custom)?);
            }
        }
        Ok(Self {
            address,
            blacklisted_cross_borrow_collaterals,
        })
    }
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ActiveTick {
    pub idx: i32,
    pub liquidity: U256,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Tick {
    pub idx: i32,
    pub liquidity_net: I256,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct LiquidityInRange {
    pub from: i32,
    pub to: i32,
    pub liquidity: U256,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct ActiveTickAndLiquidityInRange {
    pub active_tick: ActiveTick,
    pub liquidity_in_range: LiquidityInRange,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ResolveTokensQuery {
    pub with_usd_prices: Option<bool>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ResolveAmmPoolsQuery {
    pub with_usd_tvls: Option<bool>,
    pub with_liquidity: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TickRange {
    pub from: i32,
    pub to: i32,
}

impl Serialize for TickRange {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&format!("{}:{}", self.from, self.to))
    }
}

impl<'de> Deserialize<'de> for TickRange {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        let parts: Vec<&str> = s.split(':').collect();
        if parts.len() != 2 {
            return Err(serde::de::Error::custom("invalid range format"));
        }
        let from = parts[0].parse::<i32>().map_err(serde::de::Error::custom)?;
        let to = parts[1].parse::<i32>().map_err(serde::de::Error::custom)?;
        Ok(Self { from, to })
    }
}

impl fmt::Display for TickRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} -> {}", self.from, self.to)
    }
}

#[derive(Serialize, Deserialize)]
pub struct CampaignAprDataSelector {
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub distributables: Vec<Distributable>,
    pub target: CampaignTarget,
    pub specification: Option<Specification>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct CampaignAprData {
    pub apr: Option<f64>,
    pub total_usd_tvl: f64,
    pub apr_adjusted_usd_tvl: f64,
    pub daily_usd_rewards: Option<f64>,
    pub daily_points_per_1k: Option<f64>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct DistributableData {
    pub usd_price: f64,
    pub decimals: i32,
}

#[derive(Default, Serialize, Deserialize)]
pub struct AprData {
    pub distributable_datas: HashMap<Address, DistributableData>,
    pub by_campaign: HashMap<B256, CampaignAprData>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct WhitelistedToken {
    pub address: Address,
    pub minimum_rate: U256,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum ActivityTransactionId {
    B256(B256),
    B512(#[serde(with = "base58_b512")] B512),
    Numeric(U256),
}

mod base58_b512 {
    use alloy::primitives::B512;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(value: &B512, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&bs58::encode(value.as_slice()).into_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<B512, D::Error> {
        let encoded = String::deserialize(deserializer)?;
        let bytes = bs58::decode(&encoded).into_vec().map_err(Error::custom)?;
        B512::try_from(bytes.as_slice()).map_err(Error::custom)
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ActivityTransaction {
    pub id: ActivityTransactionId,
    pub timestamp: NaiveDateTime,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ActivityClaimReward {
    pub token_address: Address,
    pub amount: U256,
    pub receiver: Address,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum ActivitiesPayload {
    ClaimReward(ActivityClaimReward),
    CreateCampaign(B256),
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Activity {
    pub id: alloy::primitives::Bytes,
    pub transaction: ActivityTransaction,
    pub payload: ActivitiesPayload,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct DataHash {
    pub timestamp: NaiveDateTime,
    pub data_hash: B256,
}
