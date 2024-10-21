pub mod concentrated_liquidity;
pub mod full_range_liquidity;

use std::{collections::HashMap, sync::Arc};

use alloy::primitives::{Address, U256};
use chrono::{NaiveDateTime, TimeDelta};
use metrom_commons::types::specification::{KpiGoal, KpiSpecification};
use metrom_resolver_client::{ResolveError, ResolverClient};
use ruint::uint;
use thiserror::Error;

use crate::db::campaigns::ProcessableCampaign;

static ONE_MILLION: U256 = uint!(1_000_000_U256);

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
) -> Result<(NaiveDateTime, f64, f64), ProcessPeriodError> {
    let campaign_duration = get_elapsed_seconds(campaign.from, campaign.to)
        .map_err(ProcessPeriodError::GetCampaignDuration)?;

    let updating_from = campaign.updated_at.ok_or(ProcessPeriodError::NoUpdatedAt)?;
    let updating_to = updating_to.min(campaign.to);
    let update_period_duration = get_elapsed_seconds(updating_from, updating_to)
        .map_err(ProcessPeriodError::UpdatePeriodDuration)?;

    let period_rewards_percentage = update_period_duration / campaign_duration;

    Ok((
        updating_to,
        update_period_duration,
        period_rewards_percentage,
    ))
}

async fn process_kpi(
    resolver: Arc<ResolverClient>,
    chain_id: i32,
    pool_address: Address,
    kpi: &KpiSpecification,
) -> Result<f64, ResolveError> {
    let reached_percentage =
        reached_goal_percentage(resolver.clone(), &kpi.goal, chain_id, pool_address).await?;

    let minimum_payout_percentage = kpi.minimum_payout_percentage.unwrap_or(0.0);

    let kpi_bound_percentage = 1.0 - minimum_payout_percentage;
    let kpi_reached_percentage = kpi_bound_percentage * reached_percentage;

    Ok(minimum_payout_percentage + kpi_reached_percentage)
}

async fn reached_goal_percentage(
    resolver: Arc<ResolverClient>,
    goal: &KpiGoal,
    chain_id: i32,
    pool_address: Address,
) -> Result<f64, ResolveError> {
    let percentage = match goal {
        KpiGoal::RangePoolTvl {
            lower_usd_target,
            upper_usd_target,
        } => {
            // TODO: instead of making a spot measurement here, let's try to have an average
            // TODO: additionally, this TVL measurement is done for the present, but campaigns are
            // processed "in the past", offset to avoid reorg issues, this also needs to be addressed
            let tvl = resolver.resolve_tvl(chain_id, pool_address).await?;

            if tvl <= *lower_usd_target {
                0.0
            } else if tvl >= *upper_usd_target {
                1.0
            } else {
                let total_range = upper_usd_target - lower_usd_target;
                let reached_range = tvl - lower_usd_target;
                reached_range / total_range
            }
        }
    };

    Ok(percentage)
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
