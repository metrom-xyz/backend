use metrom_commons::types::{
    address::Address, amm::Amm, amm_pool_id::AmmPoolId,
    amm_pool_liquidity_type::AmmPoolLiquidityType, serde::SerdeU256,
};
use metrom_resolver_client::AmmPoolWithTvlAndLiquidity;
use serde::Serialize;
use utoipa::ToSchema;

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

impl From<(AmmPoolId, AmmPoolWithTvlAndLiquidity)> for AmmPoolWithTvlAndLiquidityAndId {
    fn from((id, pool): (AmmPoolId, AmmPoolWithTvlAndLiquidity)) -> Self {
        Self {
            id,
            dex: pool.dex,
            amm: pool.amm,
            liquidity_type: pool.liquidity_type,
            tokens: pool.tokens.into_iter().map(|token| token.address).collect(),
            usd_tvl: pool.usd_tvl,
            fee: pool.fee,
            liquidity: pool.liquidity.into(),
        }
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LiquityV2CollateralWithAddress {
    /// The collateral address
    pub address: Address,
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
pub struct GmxV1CollateralWithAddress {
    /// The collateral address
    pub address: Address,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral TVL
    pub tvl: SerdeU256,
    /// The collateral USD TVL
    pub usd_tvl: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AaveV3CollateralWithAddress {
    /// The collateral address
    pub address: Address,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral supply
    pub supply: SerdeU256,
    /// The collateral USD supply
    pub usd_supply: f64,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral net supply
    pub net_supply: SerdeU256,
    /// The collateral USD net supply
    pub usd_net_supply: f64,
    #[schema(value_type = String, example = "10000000")]
    /// The collateral debt
    pub debt: SerdeU256,
    /// The collateral USD debt
    pub usd_debt: f64,
}
