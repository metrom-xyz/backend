use std::collections::HashMap;

use alloy::primitives::U256;
use metrom_commons::types::{
    address::Address, amm::Amm, amm_pool_liquidity_type::AmmPoolLiquidityType,
    chain_type::ChainType,
};
use serde::{Deserialize, Serialize};

// reexport this stuff
pub use metrom_chain_adapter_commons::Token;

pub type ByChainTypeAndId<I> = HashMap<ChainType, HashMap<i32, I>>;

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

impl AmmPool {
    pub fn supports_weighting(&self) -> bool {
        match self.amm {
            Amm::AlgebraIntegral | Amm::UniswapV3 | Amm::PancakeV3 => true,
            Amm::Velodrome => self.liquidity_type == AmmPoolLiquidityType::Concentrated,
            _ => false,
        }
    }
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
