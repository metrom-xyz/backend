use alloy::primitives::U256;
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tick: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sqrt_price_x96: Option<U256>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LiquityV2BaseTarget {
    pub brand: String,
    pub collateral: Address,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LiquityV2DebtTarget(pub LiquityV2BaseTarget);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LiquityV2StabilityPoolTarget(pub LiquityV2BaseTarget);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GmxV1Target {
    pub brand: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AaveV3BaseTarget {
    pub brand: String,
    pub market: Address,
    pub collateral: Address,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AaveV3SupplyTarget(pub AaveV3BaseTarget);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AaveV3BorrowTarget(pub AaveV3BaseTarget);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AaveV3NetSupplyTarget {
    pub brand: String,
    pub market: Address,
    pub collateral: Address,
    pub blacklisted_cross_borrow_collaterals: Vec<Address>,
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
pub struct Erc4626VaultTarget {
    pub brand: String,
    pub vault: Address,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum CampaignTarget {
    Empty(EmptyTarget),
    AmmPoolLiquidity(AmmPoolLiquidityTarget),
    LiquityV2Debt(LiquityV2DebtTarget),
    LiquityV2StabilityPool(LiquityV2StabilityPoolTarget),
    GmxV1Liquidity(GmxV1Target),
    AaveV3Supply(AaveV3SupplyTarget),
    AaveV3Borrow(AaveV3BorrowTarget),
    AaveV3NetSupply(AaveV3NetSupplyTarget),
    HoldFungibleAsset(HoldFungibleAssetTarget),
    Odyssey(OdysseyTarget),
    Erc4626Vault(Erc4626VaultTarget),
}

impl CampaignTarget {
    pub fn groupable(&self) -> CampaignTarget {
        match self {
            // group keys == target
            Self::Empty(_)
            | Self::LiquityV2Debt(_)
            | Self::LiquityV2StabilityPool(_)
            | Self::GmxV1Liquidity(_)
            | Self::AaveV3Supply(_)
            | Self::AaveV3Borrow(_)
            | Self::AaveV3NetSupply(_)
            | Self::HoldFungibleAsset(_)
            | Self::Odyssey(_)
            | Self::Erc4626Vault(_) => self.clone(),

            // group keys != target
            Self::AmmPoolLiquidity(target) => {
                Self::AmmPoolLiquidity(AmmPoolLiquidityTarget {
                    amm: target.amm,
                    dex: target.dex.clone(),
                    pool: target.pool,
                    // we don't care about this stateful data
                    sqrt_price_x96: None,
                    tick: None,
                })
            }
        }
    }
}

impl_from_to_sql_serde!(EmptyTarget);
impl_from_to_sql_serde!(AmmPoolLiquidityTarget);
impl_from_to_sql_serde!(LiquityV2BaseTarget);
impl_from_to_sql_serde!(LiquityV2DebtTarget);
impl_from_to_sql_serde!(LiquityV2StabilityPoolTarget);
impl_from_to_sql_serde!(GmxV1Target);
impl_from_to_sql_serde!(AaveV3BaseTarget);
impl_from_to_sql_serde!(AaveV3SupplyTarget);
impl_from_to_sql_serde!(AaveV3BorrowTarget);
impl_from_to_sql_serde!(HoldFungibleAssetTarget);
impl_from_to_sql_serde!(Erc4626VaultTarget);
impl_from_to_sql_serde!(CampaignTarget);
