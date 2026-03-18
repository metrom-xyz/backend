use std::sync::Arc;

use alloy::primitives::U256;
use metrom_commons::types::{
    campaign_target::{CampaignTarget, LiquityV2DebtTarget, LiquityV2StabilityPoolTarget},
    chain_type::ChainType,
    positions::BaseWeightedPosition,
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

use crate::{
    tasks::campaigns::process::DistributionPeriod,
    types::campaigns::{Campaign, DistributablePosition, ProcessableCampaignTarget},
};

pub mod debt;
pub mod stability_pool;

impl DistributablePosition<LiquityV2DebtTarget, 1> for BaseWeightedPosition {
    fn weights(
        &self,
        _: &Campaign,
        _: &LiquityV2DebtTarget,
        _: [U256; 1],
    ) -> anyhow::Result<[U256; 1]> {
        Ok([self.virtual_weight()])
    }
}

impl DistributablePosition<LiquityV2StabilityPoolTarget, 1> for BaseWeightedPosition {
    fn weights(
        &self,
        _: &Campaign,
        _: &LiquityV2StabilityPoolTarget,
        _: [U256; 1],
    ) -> anyhow::Result<[U256; 1]> {
        Ok([self.virtual_weight()])
    }
}

#[async_trait::async_trait]
impl ProcessableCampaignTarget for LiquityV2DebtTarget {
    fn wrap_for_update(self) -> Option<CampaignTarget> {
        None
    }

    async fn kpi_measurement(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        db: Arc<Db>,
        distribution_period: &DistributionPeriod,
    ) -> anyhow::Result<Option<f64>> {
        Ok(db
            .get_average_liquity_v2_collateral_measurements_in_range(
                chain_type,
                chain_id,
                self.0.brand.clone(),
                self.0.collateral,
                distribution_period.from,
                distribution_period.to,
            )
            .await?
            .map(|(average_minted_debt, _)| average_minted_debt))
    }
}

#[async_trait::async_trait]
impl ProcessableCampaignTarget for LiquityV2StabilityPoolTarget {
    fn wrap_for_update(self) -> Option<CampaignTarget> {
        None
    }

    async fn kpi_measurement(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        db: Arc<Db>,
        distribution_period: &DistributionPeriod,
    ) -> anyhow::Result<Option<f64>> {
        Ok(db
            .get_average_liquity_v2_collateral_measurements_in_range(
                chain_type,
                chain_id,
                self.0.brand.clone(),
                self.0.collateral,
                distribution_period.from,
                distribution_period.to,
            )
            .await?
            .map(|(_, average_stability_pool_debt)| average_stability_pool_debt))
    }
}
