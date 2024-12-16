pub mod concentrated_liquidity;
pub mod full_range_liquidity;

use std::{collections::HashMap, sync::Arc};

use alloy::primitives::{address, Address, U256};
use chrono::{NaiveDateTime, TimeDelta};
use metrom_commons::types::specification::{KpiGoal, KpiSpecification};
use ruint::uint;
use thiserror::Error;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;
use crate::{
    db::{
        campaigns::{KpiMeasurement, Position, ProcessableCampaign, UpdatedAssignments},
        ReadDbError,
    },
    types::PoolUpdate,
};

static ONE_MILLION: U256 = uint!(1_000_000_U256);
static DEFAULT_BLACKLISTED_ADDRESS: [Address; 2] = [
    address!("0000000000000000000000000000000000000000"),
    address!("000000000000000000000000000000000000dead"),
];

pub struct FinalizedUpdatesBundle {
    pub campaign: ProcessableCampaign,
    pub positions: Vec<Position>,
    pub assignments: UpdatedAssignments,
    pub kpi_measurement: Option<KpiMeasurement>,
}

#[async_trait::async_trait]
pub trait UpdatesProcessor: Send + Sync + 'static {
    fn process_update(
        &mut self,
        update: PoolUpdate,
        staking_contracts: &[Address],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>>;

    fn finalize(
        self: Box<Self>,
    ) -> Result<FinalizedUpdatesBundle, Box<dyn std::error::Error + Send + Sync>>;
}

#[derive(Error, Debug)]
pub enum PeriodRewardPercentageError {
    #[error("Could not get campaign's update block timestamp")]
    UndefinedUpdateBlockTimestamp,
    #[error("Could not get last update interval duration in seconds")]
    GetLastUpdateIntervalDuration(#[source] GetElapsedSecondsError),
}

struct DistributableReward {
    pub token: Address,
    pub initial_amount: U256,
    pub recoverable: U256,
    pub distributed: HashMap<Address, U256>,
}

struct DistributablePoints {
    pub amount: U256,
    pub distributed: HashMap<Address, U256>,
}

fn f64_to_u256(value: f64) -> U256 {
    U256::from(f64::trunc(value) as u64)
}

fn f64_to_scaled_u256(value: f64, scale: f64) -> U256 {
    U256::from(f64::trunc(value * scale) as u64)
}

#[derive(Error, Debug)]
pub enum ProcessPeriodError {
    #[error("Could not get campaign duration in seconds")]
    GetCampaignDuration(#[source] GetElapsedSecondsError),
    #[error("Could not get campaign's last updated at value")]
    NoUpdatedAt,
    #[error("Could not determine the campaign's update period duration")]
    UpdatePeriodDuration(#[source] GetElapsedSecondsError),
}

fn process_period(
    campaign: &ProcessableCampaign,
    updating_to: NaiveDateTime,
) -> Result<(NaiveDateTime, NaiveDateTime, f64, f64), ProcessPeriodError> {
    let campaign_duration = get_elapsed_seconds(campaign.from, campaign.to)
        .map_err(ProcessPeriodError::GetCampaignDuration)?;

    let updating_from = campaign.updated_at.ok_or(ProcessPeriodError::NoUpdatedAt)?;
    let updating_to = updating_to.min(campaign.to);
    let update_period_duration = get_elapsed_seconds(updating_from, updating_to)
        .map_err(ProcessPeriodError::UpdatePeriodDuration)?;

    let period_rewards_percentage = update_period_duration / campaign_duration;

    Ok((
        updating_from,
        updating_to,
        update_period_duration,
        period_rewards_percentage,
    ))
}

struct ProcessedKpi {
    goal_reached_percentage: f64,
    distributable_rewards_percentage: f64,
}

async fn process_kpi(
    db: Arc<Db>,
    chain_id: i32,
    pool_address: Address,
    from: NaiveDateTime,
    to: NaiveDateTime,
    kpi: &KpiSpecification,
) -> Result<ProcessedKpi, ReadDbError> {
    let goal_reached_percentage =
        reached_goal_percentage(db.clone(), &kpi.goal, chain_id, pool_address, from, to).await?;

    let minimum_payout_percentage = kpi.minimum_payout_percentage.unwrap_or(0.0);
    let kpi_bound_percentage = 1.0 - minimum_payout_percentage;
    let kpi_reached_percentage = kpi_bound_percentage * goal_reached_percentage.clamp(0.0, 1.0);
    let distributable_rewards_percentage = minimum_payout_percentage + kpi_reached_percentage;

    Ok(ProcessedKpi {
        goal_reached_percentage,
        distributable_rewards_percentage,
    })
}

async fn reached_goal_percentage(
    db: Arc<Db>,
    goal: &KpiGoal,
    chain_id: i32,
    pool_address: Address,
    from: NaiveDateTime,
    to: NaiveDateTime,
) -> Result<f64, ReadDbError> {
    Ok(match goal {
        KpiGoal::RangePoolTvl {
            lower_usd_target,
            upper_usd_target,
        } => {
            let average_tvl = db
                .get_average_tvl_in_range(chain_id, pool_address, from, to)
                .await?;

            if let Some(average_tvl) = average_tvl {
                let total_range = upper_usd_target - lower_usd_target;
                let reached_range = average_tvl - lower_usd_target;
                reached_range / total_range
            } else {
                // Something went wrong here, as there is no average measurement... we
                // just distribute everything to LPs as a fallback
                1.0
            }
        }
    })
}

#[derive(Error, Debug)]
pub enum GetElapsedSecondsError {
    #[error("The duration from the given from to the given to is negative")]
    Negative,
}

fn get_elapsed_seconds(
    from: NaiveDateTime,
    to: NaiveDateTime,
) -> Result<f64, GetElapsedSecondsError> {
    let duration = to - from;
    if duration < TimeDelta::zero() {
        Err(GetElapsedSecondsError::Negative)
    } else {
        Ok(duration.num_seconds() as f64)
    }
}
