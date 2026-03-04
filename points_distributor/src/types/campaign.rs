use std::collections::HashMap;

use chrono::NaiveDateTime;
use metrom_commons::types::{address::Address, amm_pool_id::AmmPoolId, chain_type::ChainType};
use metrom_data_sources::traits::amm::{
    concentrated_liquidity::ConcentratedLiquidityAmmPool,
    full_range_liquidity::FullRangeLiquidityAmmPool,
};
use metrom_points_commons::SupportedAmm;
use serde::Deserialize;

use crate::types::positions::{
    BasePositions, ConcentratedLiquidityAmmPoolPositions, FullRangeLiquidityAmmPoolPositions,
};

#[derive(Debug, Deserialize, Clone)]
pub struct LiquityCollateralTarget {
    pub collateral: Address,
}

#[derive(Debug, Deserialize, Clone)]
pub struct PriceRange {
    pub from: i32,
    pub to: i32,
}

#[derive(Debug, Deserialize, Clone)]
pub struct AmmPoolLiquidityTarget {
    pub amm: SupportedAmm,
    pub dex: String,
    pub pool_id: AmmPoolId,
    pub invert_tokens: bool,
    pub weight_target_token: Option<Address>,
    pub weight_target_token0: Option<bool>,
    pub price_range: Option<PriceRange>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct AmmPoolNetSwapVolumeTarget {
    pub pool_id: AmmPoolId,
    pub token_address: Address,
    pub token_decimals: i32,
}

#[derive(Debug, Deserialize, Clone)]
pub struct GmxV1Target {
    pub brand: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct OdysseyTarget {
    pub brand: String,
    pub strategy_id: i32,
    pub asset: Address,
}

#[derive(Debug, Deserialize, Clone)]
pub struct ChateauTarget {
    pub brand: String,
}

#[derive(Debug, Deserialize, Clone)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "type")]
pub enum CampaignTarget {
    LiquityV2Debt(LiquityCollateralTarget),
    LiquityV2StabilityPool(LiquityCollateralTarget),
    AmmPoolLiquidity(AmmPoolLiquidityTarget),
    AmmPoolNetSwapVolume(AmmPoolNetSwapVolumeTarget),
    GmxV1Liquidity(GmxV1Target),
    Odyssey(OdysseyTarget),
    ChateauNetMint(ChateauTarget),
}

#[derive(Debug)]
pub struct Campaign {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub id: i32,
    pub brand: String,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub target: CampaignTarget,
    pub interval_seconds: i32,
    pub multiplier: f64,
}

#[derive(Debug)]
pub struct DistributionSnapshot {
    pub timestamp: NaiveDateTime,
    pub account: Address,
    pub amount: f64,
}

pub struct ProcessedCampaign {
    pub campaign: Campaign,
    pub concentrated_liquidity_amm_pool: Option<ConcentratedLiquidityAmmPool>,
    pub full_range_liquidity_amm_pool: Option<FullRangeLiquidityAmmPool>,
    pub base_positions: BasePositions,
    pub concentrated_liquidity_amm_pool_positions: ConcentratedLiquidityAmmPoolPositions,
    pub full_range_liquidity_amm_pool_positions: FullRangeLiquidityAmmPoolPositions,
    pub point_distributions: HashMap<Address, f64>,
    pub point_distribution_snapshots: Vec<DistributionSnapshot>,
    pub usd_tvl: f64,
}
