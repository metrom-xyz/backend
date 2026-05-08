use metrom_commons::types::{
    address::Address, amm::Amm, amm_pool_id::AmmPoolId,
    amm_pool_liquidity_type::AmmPoolLiquidityType, serde::SerdeU256,
};
use metrom_resolver_client::AmmPool;
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AmmPoolWithId {
    #[serde(flatten)]
    pub base: AmmPool,
    /// The pool's id
    pub id: AmmPoolId,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AmmPoolWithTvlAndLiquidityAndId {
    /// The pool's id
    pub id: AmmPoolId,
    #[schema(example = "uniswap-v3")]
    /// The pool's dex
    pub dex: String,
    #[schema(example = "uniswap-v3")]
    /// The pool's AMM
    pub amm: Amm,
    #[schema(example = "concentrated")]
    /// The pool's liquidity type
    pub liquidity_type: AmmPoolLiquidityType,
    /// The pool's token addresses
    pub tokens: Vec<Address>,
    /// The pool's USD TVL
    pub usd_tvl: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The pool's fee
    pub fee: Option<f64>,
    #[schema(value_type = String, example = "10000000")]
    /// The pool's liquidity
    pub liquidity: SerdeU256,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LiquityV2Collateral {
    /// The collateral address
    pub address: Address,
    /// The collateral deicmals
    pub decimals: i32,
    /// The collateral symbol
    pub symbol: String,
    /// The collateral name
    pub name: String,
    /// The collateral USD price
    pub usd_price: f64,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral TVL
    pub tvl: SerdeU256,
    /// The collateral USD TVL
    pub usd_tvl: f64,
    /// The minted debt
    pub minted_debt: f64,
    /// The stability pool debt
    pub stability_pool_debt: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GmxV1Collateral {
    /// The collateral address
    pub address: Address,
    /// The collateral deicmals
    pub decimals: i32,
    /// The collateral symbol
    pub symbol: String,
    /// The collateral name
    pub name: String,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral TVL
    pub tvl: SerdeU256,
    /// The collateral USD TVL
    pub usd_tvl: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AaveV3Collateral {
    /// The collateral address
    pub address: Address,
    /// The collateral deicmals
    pub decimals: i32,
    /// The collateral symbol
    pub symbol: String,
    /// The collateral name
    pub name: String,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral supply
    pub supply: SerdeU256,
    /// The collateral USD supply
    pub usd_supply: f64,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral debt
    pub debt: SerdeU256,
    /// The collateral USD debt
    pub usd_debt: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OdysseyStrategyAsset {
    /// The asset's address
    pub address: Address,
    /// The asset's deicmals
    pub decimals: i32,
    /// The asset's symbol
    pub symbol: String,
    /// The asset's name
    pub name: String,
    #[schema(value_type = String, example = "10000000")]
    /// The asset's total deposited
    pub total_deposited: SerdeU256,
    /// The asset's USD total deposited
    pub usd_total_deposited: f64,
    #[schema(value_type = String, example = "10000000")]
    /// The asset's total deposited
    pub total_allocated: SerdeU256,
    /// The asset's USD total allocated
    pub usd_total_allocated: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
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
    #[schema(value_type = String, example = "100288918")]
    /// Total assets currently held by the vault, in underlying units.
    pub total_assets: SerdeU256,
    /// USD value of the vault's total assets.
    pub usd_tvl: f64,
}
