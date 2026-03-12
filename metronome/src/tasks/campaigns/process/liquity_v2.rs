use std::sync::Arc;

use alloy::primitives::U256;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        address::Address,
        campaign_target::{CampaignTarget, LiquityV2Target},
        chain_type::ChainType,
        positions::BaseWeightedPosition,
        specification::{Distribution, KpiGoal, Specification},
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

use crate::{
    tasks::campaigns::process::{DistributionPeriod, distributor::ProcessedKpi},
    types::campaigns::{Campaign, DistributablePosition, KpiMeasurement, StoreableCampaignTarget},
    utils::f64_to_ppm,
};

pub mod debt;
pub mod stability_pool;

impl DistributablePosition<LiquityV2Target, 1> for BaseWeightedPosition {
    fn weights(
        &self,
        _: &Campaign,
        _: &LiquityV2Target,
        _: [U256; 1],
    ) -> anyhow::Result<[U256; 1]> {
        Ok([self.virtual_weight()])
    }
}

impl StoreableCampaignTarget for LiquityV2Target {
    fn wrap_for_update(self) -> Option<CampaignTarget> {
        None
    }
}

// TODO: part of this function is the same as the one used for AMM pool liquidity.
// Consider extracting the common logic in a third function.
#[allow(clippy::too_many_arguments)]
pub async fn process_kpi(
    db: Arc<Db>,
    chain_type: ChainType,
    chain_id: i32,
    brand: String,
    collateral: Address,
    distribution_period: DistributionPeriod,
    specification: Option<&Specification>,
    debt: bool,
) -> anyhow::Result<ProcessedKpi> {
    if let Some(specification) = specification
        && let Some(ref distribution) = specification.distribution
        && let Distribution::Kpi(kpi) = distribution
    {
        let goal_reached_percentage = reached_goal_percentage(
            db.clone(),
            &kpi.goal,
            chain_type,
            chain_id,
            brand,
            collateral,
            distribution_period,
            debt,
        )
        .await?;

        let minimum_payout_percentage = kpi.minimum_payout_percentage.unwrap_or(0.0);
        let kpi_bound_percentage = 1.0 - minimum_payout_percentage;
        let kpi_reached_percentage = kpi_bound_percentage * goal_reached_percentage.clamp(0.0, 1.0);
        let distributable_percentage =
            f64_to_ppm(minimum_payout_percentage + kpi_reached_percentage);

        Ok(ProcessedKpi {
            measurement: Some(KpiMeasurement {
                from: distribution_period.from,
                to: distribution_period.to,
                percentage: goal_reached_percentage,
            }),
            distributable_percentage,
        })
    } else {
        Ok(ProcessedKpi {
            measurement: None,
            distributable_percentage: U256_1_000_000,
        })
    }
}

// TODO: part of this function is the same as the one used for AMM pool liquidity.
// Consider extracting the common logic in a third function.
#[allow(clippy::too_many_arguments)]
async fn reached_goal_percentage(
    db: Arc<Db>,
    goal: &KpiGoal,
    chain_type: ChainType,
    chain_id: i32,
    brand: String,
    collateral: Address,
    distribution_period: DistributionPeriod,
    debt: bool,
) -> anyhow::Result<f64> {
    Ok(match goal {
        KpiGoal::RangePoolTvl {
            lower_usd_target,
            upper_usd_target,
        } => {
            let average_measurements = db
                .get_average_liquity_v2_collateral_measurements_in_range(
                    chain_type,
                    chain_id,
                    brand,
                    collateral,
                    distribution_period.from,
                    distribution_period.to,
                )
                .await?;

            if let Some((average_minted_debt, average_stability_pool_debt)) = average_measurements {
                let total_range = upper_usd_target - lower_usd_target;
                let measurement = if debt {
                    average_minted_debt
                } else {
                    average_stability_pool_debt
                };
                let reached_range = measurement - lower_usd_target;
                reached_range / total_range
            } else {
                // Something went wrong here, as there is no average measurement... we
                // just distribute everything to LPs as a fallback
                1.0
            }
        }
    })
}
