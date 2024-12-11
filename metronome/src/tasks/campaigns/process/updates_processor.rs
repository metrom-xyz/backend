pub mod concentrated_liquidity;
pub mod full_range_liquidity;

use std::{collections::HashMap, sync::Arc};

use alloy::primitives::{Address, U256};
use chrono::{NaiveDateTime, TimeDelta};
use metrom_commons::types::specification::{KpiGoal, KpiSpecification};
use ruint::uint;
use thiserror::Error;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;
use crate::db::{
    campaigns::{KpiMeasurement, Position, ProcessableCampaign, UpdatedAssignments},
    ReadDbError,
};

static ONE_MILLION: U256 = uint!(1_000_000_U256);

pub struct FinalizedUpdatesBundle {
    pub campaign: ProcessableCampaign,
    pub positions: Vec<Position>,
    pub assignments: UpdatedAssignments,
    pub kpi_measurement: Option<KpiMeasurement>,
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

#[cfg(test)]
mod test {
    #[macro_export]
    macro_rules! test_updates_processor_scenario {
        ({
            processor_type: $processor_type:ty,
            campaign: {
                from: $campaign_from:expr,
                to: $campaign_to:expr,
                amm: $campaign_amm:expr,
                tick: $campaign_tick:expr,
                points: $campaign_points:expr,
                specification: $campaign_specification:expr
            },
            positions: [$($position:expr),*],
            rewards: [
                $({
                    token_address: $reward_token_address:expr,
                    amount: $reward_amount:expr
                }),*
            ],
            mocked_average_tvl: $mocked_average_tvl:expr,
            updates: [
                $($update:expr),*
            ],
            assertions: {
                kpi_measurement_percentage: $kpi_measurement_percentage_assertion:expr,
                rewards_assignments: {
                    length: $rewards_assignment_length_assertion:expr,
                    matches: [
                        $({
                            account: $rewards_assignment_account_assertion:expr,
                            token_address: $rewards_assignment_token_address_assertion:expr,
                            amount: $rewards_assignment_amount_assertion:expr
                        }),*
                    ]
                },
                points_assignments: {
                    length: $points_assignment_length_assertion:expr,
                    matches: [
                        $({
                            account: $points_assignment_account_assertion:expr,
                            amount: $points_assignment_amount_assertion:expr
                        }),*
                    ]
                }
            }
        }) => {
            let mut db = Db::default();
            let chain_id = 1;
            let pool_address = Address::random();

            if let Some(mocked_average_tvl) = $mocked_average_tvl {
                db.expect_get_average_tvl_in_range()
                    .times(1)
                    .withf(move |arg_chain_id, arg_pool_address, arg_from, arg_to| {
                        assert_eq!(*arg_chain_id, chain_id);
                        assert_eq!(*arg_pool_address, pool_address);
                        assert_eq!(*arg_from, $campaign_from);
                        assert_eq!(*arg_to, $campaign_to);
                        true
                    })
                    .return_once(move |_, _, _, _| Ok(mocked_average_tvl));
            }

            let campaign = ProcessableCampaign {
                id: B256::ZERO,
                from: $campaign_from,
                to: $campaign_to,
                dex: "amm".into(),
                amm: $campaign_amm,
                pool_address,
                points: $campaign_points,
                tick: $campaign_tick,
                updated_at: Some($campaign_from),
                specification: $campaign_specification,
            };

            let rewards = vec![
                $(Reward {
                    token_address: $reward_token_address,
                    amount: $reward_amount,
                }),*
            ];

            let positions = vec![$($position),*];

            #[allow(clippy::unused_mut)]
            #[allow(unused_mut)]
            let mut updater = <$processor_type>::new(
                chain_id,
                Arc::new(db),
                campaign.clone(),
                rewards,
                positions,
                $campaign_to,
            )
            .await
            .unwrap();

            $(updater.process_update($update).unwrap();)*

            let finalized = updater.finalize().unwrap();

            if let Some(kpi_measurement_percentage) = $kpi_measurement_percentage_assertion {
                assert_eq!(finalized.kpi_measurement.unwrap().percentage, kpi_measurement_percentage);
            } else {
                assert!(finalized.kpi_measurement.is_none());
            }

            if $campaign_points.is_none() {
                match finalized.assignments {
                    UpdatedAssignments::Rewards(assignments) => {
                        assert_eq!(assignments.len(), $rewards_assignment_length_assertion);

                        $(
                            assert!(
                                assignments.contains(&RewardAssignment {
                                    account: $rewards_assignment_account_assertion,
                                    token_address: $rewards_assignment_token_address_assertion,
                                    amount: $rewards_assignment_amount_assertion
                                })
                            );
                        )*
                    },
                    _ => panic!("unexpected updated assignments variant (expected rewards, got points)"),
                };
            } else {
                match finalized.assignments {
                    UpdatedAssignments::Points(assignments) => {
                        assert_eq!(assignments.len(), $points_assignment_length_assertion);

                        $(
                            assert!(
                                assignments.contains(&PointAssignment {
                                    account: $points_assignment_account_assertion,
                                    amount: $points_assignment_amount_assertion
                                })
                            );
                        )*
                    },
                    _ => panic!("unexpected updated assignments variant (expected points, got rewards)"),
                };
            }
        };
    }
}
