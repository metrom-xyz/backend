use std::sync::Arc;

use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        aave_v3::AaveV3Target,
        address::Address,
        chain_type::ChainType,
        positions::{BaseWeightedPosition, BaseWeightedPositions},
        specification::{KpiGoal, Specification},
    },
};
use metrom_data_sources::traits::{Update, aave_v3::AaveV3UpdateEvent};
use tracing::Instrument;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

use crate::{
    tasks::campaigns::process::{
        DistributionPeriod,
        distributor::{
            DistributablePosition, Distributor, FinalizedDistributionsBundle, ProcessedKpi,
        },
        updates_processor::UpdatesProcessor,
    },
    types::campaigns::{KpiMeasurement, ProcessableTargetedCampaign},
    utils::f64_to_scaled_u256,
};

pub mod borrow;
pub mod net_supply;
pub mod supply;

pub enum AaveV3Action {
    Supply,
    Borrow,
    NetSupply,
}

// TODO: part of this function is the same as the one used for AMM pool liquidity and Liquity v2.
// Consider extracting the common logic in a third function.
#[allow(clippy::too_many_arguments)]
pub async fn process_kpi(
    db: Arc<Db>,
    chain_type: ChainType,
    chain_id: i32,
    brand: String,
    market: Address,
    collateral: Address,
    distribution_period: DistributionPeriod,
    specification: Option<&Specification>,
    action: AaveV3Action,
) -> anyhow::Result<ProcessedKpi> {
    if let Some(kpi) = specification.and_then(|specification| specification.kpi.as_ref()) {
        let goal_reached_percentage = reached_goal_percentage(
            db.clone(),
            &kpi.goal,
            chain_type,
            chain_id,
            brand,
            market,
            collateral,
            distribution_period,
            action,
        )
        .in_current_span()
        .await?;

        let minimum_payout_percentage = kpi.minimum_payout_percentage.unwrap_or(0.0);
        let kpi_bound_percentage = 1.0 - minimum_payout_percentage;
        let kpi_reached_percentage = kpi_bound_percentage * goal_reached_percentage.clamp(0.0, 1.0);
        let distributable_percentage =
            f64_to_scaled_u256(minimum_payout_percentage + kpi_reached_percentage);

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
    market: Address,
    collateral: Address,
    distribution_period: DistributionPeriod,
    action: AaveV3Action,
) -> anyhow::Result<f64> {
    Ok(match goal {
        KpiGoal::RangePoolTvl {
            lower_usd_target,
            upper_usd_target,
        } => {
            let average_measurements = db
                .get_average_aave_v3_collateral_measurements_in_range(
                    chain_type,
                    chain_id,
                    brand,
                    market,
                    collateral,
                    distribution_period.from,
                    distribution_period.to,
                )
                .in_current_span()
                .await?;

            if let Some((average_supply, average_debt)) = average_measurements {
                let total_range = upper_usd_target - lower_usd_target;
                let measurement = match action {
                    AaveV3Action::Supply => average_supply,
                    AaveV3Action::Borrow => average_debt,
                    AaveV3Action::NetSupply => average_supply,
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

impl DistributablePosition<AaveV3Target> for BaseWeightedPosition {
    fn owner(&self) -> Address {
        self.owner
    }

    fn active_weight(&self, _: &ProcessableTargetedCampaign<AaveV3Target>) -> anyhow::Result<U256> {
        Ok(self.virtual_weight())
    }
}

pub struct BaseProcessor(pub Distributor<AaveV3Target, BaseWeightedPosition>);

impl BaseProcessor {
    pub async fn new(
        chain_type: ChainType,
        campaign: ProcessableTargetedCampaign<AaveV3Target>,
        distribution_period: DistributionPeriod,
        positions: BaseWeightedPositions,
        processed_kpi: Option<ProcessedKpi>,
        whitelist: Option<Vec<Address>>,
        blacklist: Option<Vec<Address>>,
    ) -> Self {
        Self(
            Distributor::new(
                chain_type,
                campaign,
                distribution_period,
                positions,
                processed_kpi,
                whitelist,
                blacklist,
            )
            .in_current_span()
            .await,
        )
    }
}

impl UpdatesProcessor<AaveV3Target, BaseWeightedPosition, AaveV3UpdateEvent> for BaseProcessor {
    fn process_update(&mut self, update: Update<AaveV3UpdateEvent>) -> anyhow::Result<()> {
        self.0.distribute(update.timestamp)?;

        let positions = self.0.positions();

        match update.event {
            AaveV3UpdateEvent::LiquidityChange {
                position_id,
                owner,
                delta,
                ..
            } => {
                match positions.base_position_by_id(&position_id) {
                    Some(position) => {
                        position.apply_weight_delta_no_negative_weight(delta)?;
                    }
                    None => {
                        let resolved_delta: U256 = delta.try_into().with_context(|| {
                            format!(
                                "Negative delta for new position with id {position_id} for owner {owner}",
                            )
                        })?;

                        positions.insert_base(BaseWeightedPosition::new_non_negative(
                            position_id,
                            owner,
                            resolved_delta,
                            None,
                        ));
                    }
                };
            }
        }

        Ok(())
    }

    fn finalize(
        self,
    ) -> anyhow::Result<FinalizedDistributionsBundle<AaveV3Target, BaseWeightedPosition>> {
        let finalized_bundle = self.0.finalize()?;

        Ok(FinalizedDistributionsBundle {
            campaign: finalized_bundle.campaign,
            distributions: finalized_bundle.distributions,
            kpi_measurement: finalized_bundle.kpi_measurement,
            positions: finalized_bundle.positions,
        })
    }
}
