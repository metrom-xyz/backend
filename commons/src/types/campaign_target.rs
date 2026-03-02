use alloy::primitives::U256;
use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::{
    impl_from_to_sql_serde,
    types::{address::Address, amm::Amm, amm_pool_id::AmmPoolId},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmptyTarget {}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AmmPoolLiquidityTarget {
    pub amm: Amm,
    pub dex: String,
    pub pool: AmmPoolId,
    pub tick: Option<i32>,
    pub sqrt_price_x96: Option<U256>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LiquityV2Target {
    pub brand: String,
    pub collateral: Address,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GmxV1Target {
    pub brand: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AaveV3Target {
    pub brand: String,
    pub market: Address,
    pub collateral: Address,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AaveV3NetSupplyTarget {
    pub brand: String,
    pub market: Address,
    pub collateral: Address,
    pub blacklisted_cross_borrow_collaterals: Vec<Address>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AaveV3BridgeAndSupplyTarget {
    pub bridge_brand: String,
    pub aave_v3_brand: String,
    pub aave_v3_market: Address,
    pub aave_v3_collateral: Address,
    pub boosting_factor: Option<U256>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HoldFungibleAssetTarget {
    pub asset: Address,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OdysseyTarget {
    pub brand: String,
    pub strategy_id: i32,
    pub asset: Address,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum CampaignTarget {
    Empty(EmptyTarget),
    AmmPoolLiquidity(AmmPoolLiquidityTarget),
    LiquityV2Debt(LiquityV2Target),
    LiquityV2StabilityPool(LiquityV2Target),
    GmxV1Liquidity(GmxV1Target),
    AaveV3Supply(AaveV3Target),
    AaveV3Borrow(AaveV3Target),
    AaveV3NetSupply(AaveV3NetSupplyTarget),
    AaveV3BridgeAndSupply(AaveV3BridgeAndSupplyTarget),
    JumperWhitelistedAmmPoolLiquidity(AmmPoolLiquidityTarget),
    HoldFungibleAsset(HoldFungibleAssetTarget),
    Odyssey(OdysseyTarget),
}

impl CampaignTarget {
    pub fn group_key(&self) -> anyhow::Result<serde_json::Value> {
        match self {
            // group keys == target
            Self::Empty(target) => serde_json::to_value(target),
            Self::LiquityV2Debt(target) | Self::LiquityV2StabilityPool(target) => {
                serde_json::to_value(target)
            }
            Self::GmxV1Liquidity(target) => serde_json::to_value(target),
            Self::AaveV3Supply(target) | Self::AaveV3Borrow(target) => serde_json::to_value(target),
            Self::AaveV3NetSupply(target) => serde_json::to_value(target),
            Self::HoldFungibleAsset(target) => serde_json::to_value(target),
            Self::Odyssey(target) => serde_json::to_value(target),

            // group keys != target
            Self::AmmPoolLiquidity(target) | Self::JumperWhitelistedAmmPoolLiquidity(target) => {
                serde_json::to_value(AmmPoolLiquidityTarget {
                    amm: target.amm,
                    dex: target.dex.clone(),
                    pool: target.pool,
                    // we don't care about this stateful data
                    sqrt_price_x96: None,
                    tick: None,
                })
            }
            Self::AaveV3BridgeAndSupply(target) => {
                serde_json::to_value(AaveV3BridgeAndSupplyTarget {
                    bridge_brand: target.bridge_brand.clone(),
                    aave_v3_brand: target.aave_v3_brand.clone(),
                    aave_v3_market: target.aave_v3_market,
                    aave_v3_collateral: target.aave_v3_collateral,
                    // we don't care about this
                    boosting_factor: None,
                })
            }
        }
        .context("Could not convert campaign target to group key")
    }
}

impl_from_to_sql_serde!(EmptyTarget);
impl_from_to_sql_serde!(AmmPoolLiquidityTarget);
impl_from_to_sql_serde!(LiquityV2Target);
impl_from_to_sql_serde!(GmxV1Target);
impl_from_to_sql_serde!(AaveV3Target);
impl_from_to_sql_serde!(AaveV3BridgeAndSupplyTarget);
impl_from_to_sql_serde!(HoldFungibleAssetTarget);
impl_from_to_sql_serde!(CampaignTarget);
