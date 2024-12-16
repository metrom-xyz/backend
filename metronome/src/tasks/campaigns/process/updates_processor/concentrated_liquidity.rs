use std::{
    collections::{hash_map::Entry, HashMap},
    sync::Arc,
};

use alloy::primitives::{Address, BigIntConversionError, Bytes, I256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::merkle_tree::RewardAssignment;
use thiserror::Error;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;
use crate::{
    db::{
        campaigns::{
            KpiMeasurement, PointAssignment, Position, ProcessableCampaign,
            ProcessableCampaignDistributables, UpdatedAssignments,
        },
        ReadDbError,
    },
    types::{ConcentratedPoolUpdatePayload, PoolUpdate, PoolUpdatePayload},
};

use super::{
    f64_to_scaled_u256, f64_to_u256, get_elapsed_seconds, process_kpi, process_period,
    DistributablePoints, DistributableReward, FinalizedUpdatesBundle, PeriodRewardPercentageError,
    ProcessPeriodError, UpdatesProcessor, DEFAULT_BLACKLISTED_ADDRESS, ONE_MILLION,
};

#[derive(Debug)]
pub struct ConcentratedPosition {
    pub id: Bytes,
    pub owner: Address,
    pub liquidity: U256,
    pub direct: bool,
    pub lower_tick: I256,
    pub upper_tick: I256,
}

impl ConcentratedPosition {
    pub fn is_active(
        &self,
        whitelist: &Option<&Vec<Address>>,
        blacklist: &Option<&Vec<Address>>,
        tick: I256,
    ) -> bool {
        if DEFAULT_BLACKLISTED_ADDRESS.contains(&self.owner) {
            return false;
        }

        if let Some(whitelist) = whitelist {
            if !whitelist.contains(&self.owner) {
                return false;
            }
        }

        if let Some(blacklist) = blacklist {
            if blacklist.contains(&self.owner) {
                return false;
            }
        }

        !self.liquidity.is_zero() && self.lower_tick <= tick && self.upper_tick >= tick
    }
}

#[derive(Error, Debug)]
pub enum ConcentratedPositionFromPositionError {
    #[error("Missing direct attribute")]
    Direct,
    #[error("Missing lower tick attribute")]
    LowerTick,
    #[error("Missing upper tick attribute")]
    UpperTick,
}

impl TryFrom<Position> for ConcentratedPosition {
    type Error = ConcentratedPositionFromPositionError;

    fn try_from(value: Position) -> Result<Self, Self::Error> {
        Ok(Self {
            id: value.id,
            owner: value.owner,
            liquidity: value.liquidity,
            direct: value
                .direct
                .ok_or(ConcentratedPositionFromPositionError::Direct)?,
            lower_tick: value
                .lower_tick
                .ok_or(ConcentratedPositionFromPositionError::LowerTick)?,
            upper_tick: value
                .upper_tick
                .ok_or(ConcentratedPositionFromPositionError::UpperTick)?,
        })
    }
}

#[derive(Error, Debug)]
pub enum NewConcentratedLiquidityUpdatesProcessorError {
    #[error("Pool tick is not set: cannot determine the amount of currently active positions")]
    NoPoolTick,
    #[error("Could not convert position to concentrated liquidity position")]
    ConvertPosition(#[source] ConcentratedPositionFromPositionError),
    #[error("Could not process the campaign's update period")]
    ProcessPeriod(#[source] ProcessPeriodError),
    #[error("Could not process the campaign's KPI specification")]
    ProcessKpi(#[source] ReadDbError),
}

#[derive(Error, Debug)]
pub enum ProcessUpdateError {
    #[error("Could not consolidate rewards")]
    ConsolidateRewards(#[source] PeriodRewardPercentageError),
    #[error("Could not process liquidity update")]
    LiquidityUpdate(#[source] ProcessLiquidityUpdateError),
    #[error("Full range pool update passed to concentrated liquidity updates processor")]
    FullRangePoolUpdate,
}

#[derive(Error, Debug)]
pub enum ProcessLiquidityUpdateError {
    #[error("Invalid delta {0}")]
    InvalidDelta(I256, #[source] BigIntConversionError),
    #[error("Tried to burn from non existing position")]
    NegativeBurn(#[source] BigIntConversionError),
    #[error("Tried to burn more than allowed on position")]
    BurnMoreThanAllowed,
}

pub struct ConcentratedLiquidityUpdatesProcessor {
    kpi_measurement: Option<KpiMeasurement>,
    updating_to: NaiveDateTime,
    update_period_duration: U256,
    campaign: ProcessableCampaign,
    rewards: Vec<DistributableReward>,
    points: Option<DistributablePoints>,
    current_pool_tick: I256,
    positions_by_id: HashMap<Bytes, ConcentratedPosition>,
}

impl ConcentratedLiquidityUpdatesProcessor {
    pub async fn new(
        chain_id: i32,
        db: Arc<Db>,
        campaign: ProcessableCampaign,
        positions: Vec<Position>,
        updating_to: NaiveDateTime,
    ) -> Result<Self, NewConcentratedLiquidityUpdatesProcessorError> {
        let current_pool_tick = campaign
            .pool
            .tick
            .ok_or(NewConcentratedLiquidityUpdatesProcessorError::NoPoolTick)?;

        let mut positions_by_id = HashMap::new();
        for position in positions.into_iter() {
            positions_by_id.insert(
                position.id.clone(),
                position
                    .try_into()
                    .map_err(NewConcentratedLiquidityUpdatesProcessorError::ConvertPosition)?,
            );
        }

        let (updating_from, updating_to, update_period_duration, period_rewards_percentage) =
            process_period(&campaign, updating_to)
                .map_err(NewConcentratedLiquidityUpdatesProcessorError::ProcessPeriod)?;

        let (kpi_measurement, distributable_rewards_percentage) = if let Some(kpi_specification) =
            campaign
                .specification
                .as_ref()
                .and_then(|specification| specification.kpi.as_ref())
        {
            let processed_kpi = process_kpi(
                db.clone(),
                chain_id,
                campaign.pool.address,
                updating_from,
                updating_to,
                kpi_specification,
            )
            .await
            .map_err(NewConcentratedLiquidityUpdatesProcessorError::ProcessKpi)?;
            (
                Some(KpiMeasurement {
                    from: updating_from,
                    to: updating_to,
                    percentage: processed_kpi.goal_reached_percentage,
                }),
                processed_kpi.distributable_rewards_percentage,
            )
        } else {
            (None, 1.0)
        };

        let period_rewards_percentage = f64_to_scaled_u256(period_rewards_percentage, 1_000_000.0);
        let distributable_rewards_percentage =
            f64_to_scaled_u256(distributable_rewards_percentage, 1_000_000.0);

        let (rewards, points) = match campaign.distributables {
            ProcessableCampaignDistributables::Rewards(ref rewards) => (
                rewards
                    .iter()
                    .map(|reward| {
                        let period_reward_amount =
                            reward.amount * period_rewards_percentage / ONE_MILLION;
                        let distributable_amount =
                            period_reward_amount * distributable_rewards_percentage / ONE_MILLION;
                        let recoverable_amount = period_reward_amount - distributable_amount;

                        DistributableReward {
                            token: reward.token_address,
                            initial_amount: distributable_amount,
                            recoverable: recoverable_amount,
                            distributed: HashMap::new(),
                        }
                    })
                    .collect::<Vec<DistributableReward>>(),
                None,
            ),
            ProcessableCampaignDistributables::Points(amount) => (
                vec![],
                Some(DistributablePoints {
                    amount,
                    distributed: HashMap::new(),
                }),
            ),
        };

        Ok(Self {
            kpi_measurement,
            updating_to,
            campaign,
            update_period_duration: f64_to_u256(update_period_duration),
            rewards,
            points,
            current_pool_tick,
            positions_by_id,
        })
    }

    fn resolve_period_to(&mut self, timestamp: NaiveDateTime) -> NaiveDateTime {
        timestamp.min(self.campaign.to)
    }

    fn period_reward_percentage(
        &mut self,
        resolved_to: NaiveDateTime,
    ) -> Result<U256, PeriodRewardPercentageError> {
        let last_updated_at = self
            .campaign
            .updated_at
            .ok_or(PeriodRewardPercentageError::UndefinedUpdateBlockTimestamp)?;

        let update_period_duration = get_elapsed_seconds(last_updated_at, resolved_to)
            .map_err(PeriodRewardPercentageError::GetLastUpdateIntervalDuration)?;
        let update_period_duration = f64_to_u256(update_period_duration);

        Ok(update_period_duration * ONE_MILLION / self.update_period_duration)
    }

    fn consolidate_rewards(
        &mut self,
        timestamp: NaiveDateTime,
    ) -> Result<(), PeriodRewardPercentageError> {
        let resolved_period_to = self.resolve_period_to(timestamp);
        let period_rewards_percentage = self.period_reward_percentage(resolved_period_to)?;

        let whitelist = self
            .campaign
            .specification
            .as_ref()
            .and_then(|specification| specification.whitelist.as_ref());
        let blacklist = self
            .campaign
            .specification
            .as_ref()
            .and_then(|specification| specification.blacklist.as_ref());

        let (total_active_liquidity, active_positions) = self.positions_by_id.values().fold(
            (U256::ZERO, vec![]),
            |(mut total_active_liquidity, mut active_positions), position| {
                if position.is_active(&whitelist, &blacklist, self.current_pool_tick) {
                    total_active_liquidity += position.liquidity;
                    active_positions.push(position);
                }
                (total_active_liquidity, active_positions)
            },
        );

        if let Some(points) = &mut self.points {
            let assignable_points_amount = points.amount * period_rewards_percentage / ONE_MILLION;

            for position in active_positions.iter() {
                let liquidity_percentage =
                    position.liquidity * ONE_MILLION / total_active_liquidity;
                let earned = assignable_points_amount * liquidity_percentage / ONE_MILLION;
                let distributed = points
                    .distributed
                    .entry(position.owner)
                    .or_insert_with(|| U256::ZERO);
                *distributed += earned;
            }
        } else {
            for reward in self.rewards.iter_mut() {
                let assignable_reward_amount =
                    reward.initial_amount * period_rewards_percentage / ONE_MILLION;

                if total_active_liquidity.is_zero() {
                    reward.recoverable += assignable_reward_amount;
                } else {
                    for position in active_positions.iter() {
                        let liquidity_percentage =
                            position.liquidity * ONE_MILLION / total_active_liquidity;
                        let earned = assignable_reward_amount * liquidity_percentage / ONE_MILLION;
                        let distributed = reward
                            .distributed
                            .entry(position.owner)
                            .or_insert_with(|| U256::ZERO);
                        *distributed += earned;
                    }
                }
            }
        }

        self.campaign.updated_at = Some(resolved_period_to);

        Ok(())
    }

    fn process_liquidity_update(
        &mut self,
        position_id: Bytes,
        owner: Address,
        lower_tick: I256,
        upper_tick: I256,
        direct: bool,
        delta: I256,
    ) -> Result<(), ProcessLiquidityUpdateError> {
        if let Some(position) = self.positions_by_id.get_mut(&position_id) {
            let absolute_delta: U256 = delta
                .abs()
                .try_into()
                .map_err(|err| ProcessLiquidityUpdateError::InvalidDelta(delta, err))?;
            if delta.is_negative() {
                position.liquidity = position
                    .liquidity
                    .checked_sub(absolute_delta)
                    .ok_or(ProcessLiquidityUpdateError::BurnMoreThanAllowed)?;
            } else {
                position.liquidity += absolute_delta;
            }
        } else {
            let resolved_delta: U256 = delta
                .try_into()
                .map_err(ProcessLiquidityUpdateError::NegativeBurn)?;

            self.positions_by_id.insert(
                position_id.clone(),
                ConcentratedPosition {
                    id: position_id,
                    owner,
                    liquidity: resolved_delta,
                    direct,
                    lower_tick,
                    upper_tick,
                },
            );
        }

        Ok(())
    }
}

impl UpdatesProcessor for ConcentratedLiquidityUpdatesProcessor {
    fn process_update(
        &mut self,
        update: PoolUpdate,
        staking_contracts: &[Address],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.consolidate_rewards(update.timestamp)
            .map_err(ProcessUpdateError::ConsolidateRewards)?;

        match update.payload {
            PoolUpdatePayload::FullRange(_) => Err(ProcessUpdateError::FullRangePoolUpdate)?,
            PoolUpdatePayload::Concentrated(ConcentratedPoolUpdatePayload::Liquidity {
                position_id,
                owner,
                lower_tick,
                upper_tick,
                direct,
                delta,
            }) => {
                self.process_liquidity_update(
                    position_id,
                    owner,
                    lower_tick,
                    upper_tick,
                    direct,
                    delta,
                )
                .map_err(ProcessUpdateError::LiquidityUpdate)?;
            }
            PoolUpdatePayload::Concentrated(ConcentratedPoolUpdatePayload::Transfer {
                position_id,
                to,
            }) => {
                // if the following statement is true is a staking operation. Ignore it so that the liquidity
                // is still owned by the staker in our system
                if !staking_contracts.contains(&to) {
                    // here we don't throw if we don't find the position as it might have been blacklisted
                    // for example
                    if let Entry::Occupied(entry) = self.positions_by_id.entry(position_id) {
                        entry.into_mut().owner = to;
                    }
                }
            }
            PoolUpdatePayload::Concentrated(ConcentratedPoolUpdatePayload::Tick(new_tick)) => {
                self.current_pool_tick = new_tick
            }
        };

        Ok(())
    }

    fn finalize(
        mut self: Box<Self>,
    ) -> Result<FinalizedUpdatesBundle, Box<dyn std::error::Error + Send + Sync>> {
        self.consolidate_rewards(self.updating_to)?;

        let assignments = if let Some(points) = self.points {
            let mut point_assignments: HashMap<Address, PointAssignment> = HashMap::new();

            for (account, earned) in points.distributed.into_iter() {
                if !earned.is_zero() {
                    point_assignments
                        .entry(account)
                        .or_insert_with(|| PointAssignment {
                            account,
                            amount: U256::ZERO,
                        })
                        .amount += earned;
                }
            }

            UpdatedAssignments::Points(
                point_assignments
                    .into_values()
                    .collect::<Vec<PointAssignment>>(),
            )
        } else {
            let mut reward_assignments =
                HashMap::<Address, HashMap<Address, RewardAssignment>>::new();
            for reward in self.rewards.into_iter() {
                if !reward.recoverable.is_zero() {
                    reward_assignments
                        .entry(Address::ZERO)
                        .or_default()
                        .entry(reward.token)
                        .or_insert_with(|| RewardAssignment {
                            account: Address::ZERO,
                            token_address: reward.token,
                            amount: U256::ZERO,
                        })
                        .amount += reward.recoverable;
                }

                for (account, earned) in reward.distributed.into_iter() {
                    if !earned.is_zero() {
                        reward_assignments
                            .entry(account)
                            .or_default()
                            .entry(reward.token)
                            .or_insert_with(|| RewardAssignment {
                                account,
                                token_address: reward.token,
                                amount: U256::ZERO,
                            })
                            .amount += earned;
                    }
                }
            }

            UpdatedAssignments::Rewards(
                reward_assignments
                    .into_values()
                    .flat_map(|reward_assignment_by_lp| reward_assignment_by_lp.into_values())
                    .collect::<Vec<RewardAssignment>>(),
            )
        };

        self.campaign.pool.tick = Some(self.current_pool_tick);

        Ok(FinalizedUpdatesBundle {
            campaign: self.campaign,
            positions: self
                .positions_by_id
                .into_values()
                .map(|position| Position {
                    id: position.id,
                    owner: position.owner,
                    liquidity: position.liquidity,
                    direct: Some(position.direct),
                    lower_tick: Some(position.lower_tick),
                    upper_tick: Some(position.upper_tick),
                })
                .collect(),
            assignments,
            kpi_measurement: self.kpi_measurement,
        })
    }
}

#[cfg(test)]
mod test {
    use std::cmp::Ordering;

    use alloy::primitives::B256;
    use chrono::DateTime;
    use metrom_commons::types::{
        amm::Amm,
        specification::{KpiGoal, KpiSpecification, Specification},
    };

    use crate::db::campaigns::{AmmPool, Reward};

    use super::*;

    async fn mock_average_tvl(
        db: &mut Db,
        chain_id: i32,
        pool_address: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
        tvl: Option<f64>,
    ) {
        db.expect_get_average_tvl_in_range()
            .times(1)
            .withf(move |arg_chain_id, arg_pool_address, arg_from, arg_to| {
                assert_eq!(*arg_chain_id, chain_id);
                assert_eq!(*arg_pool_address, pool_address);
                assert_eq!(*arg_from, from);
                assert_eq!(*arg_to, to);
                true
            })
            .return_once(move |_, _, _, _| Ok(tvl));
    }

    #[tokio::test]
    async fn test_success_no_liquidity() {
        let db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
            specification: None,
        };

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 2);
        assert!(kpi_measurement.is_none());

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));

        let first_reward_assignment = reward_assignments.first().unwrap();
        assert_eq!(first_reward_assignment.account, Address::ZERO);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "5000000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments.last().unwrap();
        assert_eq!(second_reward_assignment.account, owner);
        assert_eq!(second_reward_assignment.token_address, reward_token.clone());
        assert_eq!(
            second_reward_assignment.amount,
            "5000000000000000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_no_liquidity_points() {
        let db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: Address::random(),
                tick: Some("0".parse().unwrap()),
            },
            // 1 point
            distributables: ProcessableCampaignDistributables::Points(
                "10000000000000000000".parse().unwrap(),
            ),
            updated_at: Some(from),
            specification: None,
        };

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(1, Arc::new(db), campaign, vec![], to)
                .await
                .unwrap(),
        );

        let owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let assignments = match assignments {
            UpdatedAssignments::Points(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 1);
        assert!(kpi_measurement.is_none());

        let assignment = assignments.first().unwrap();
        assert_eq!(assignment.account, owner);
        assert_eq!(assignment.amount, "5000000000000000000".parse().unwrap());
    }

    #[tokio::test]
    async fn test_success_multiple() {
        let db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
            specification: None,
        };

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 2);
        assert!(kpi_measurement.is_none());

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));

        let first_reward_assignment = reward_assignments.first().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments.last().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token.clone());
        assert_eq!(
            second_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_points() {
        let db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            // 1 point
            distributables: ProcessableCampaignDistributables::Points(
                "10000000000000000000".parse().unwrap(),
            ),
            updated_at: Some(from),
            specification: None,
        };

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                vec![],
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut assignments = match assignments {
            UpdatedAssignments::Points(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 2);
        assert!(kpi_measurement.is_none());

        assignments.sort_by(|a, b| a.account.cmp(&b.account));

        let first_reward_assignment = assignments.first().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = assignments.last().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(
            second_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_rewards() {
        let db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
            specification: None,
        };

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 4);
        assert!(kpi_measurement.is_none());

        reward_assignments.sort_by(|a, b| {
            let by_account = a.account.cmp(&b.account);
            if by_account == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                by_account
            }
        });

        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "1500000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "500000".parse().unwrap());
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_no_measurements() {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
            specification: Some(Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: None,
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 0.0,
                        upper_usd_target: 100.0,
                    },
                }),
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, None).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });

        assert_eq!(reward_assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements() {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
            specification: Some(Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: None,
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 0.0,
                        upper_usd_target: 100.0,
                    },
                }),
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 3);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "5000000000000000000".parse().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "3750000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "1250000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements() {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
            specification: Some(Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: Some(0.5),
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 0.0,
                        upper_usd_target: 100.0,
                    },
                }),
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, None).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements() {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
            specification: Some(Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: Some(0.5),
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 0.0,
                        upper_usd_target: 100.0,
                    },
                }),
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 3);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "5625000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "1875000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
            specification: Some(Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: None,
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 100.0,
                        upper_usd_target: 200.0,
                    },
                }),
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 1);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, -0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
            specification: Some(Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: None,
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 100.0,
                        upper_usd_target: 200.0,
                    },
                }),
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(100.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 1);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 0.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
            specification: Some(Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: None,
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 100.0,
                        upper_usd_target: 200.0,
                    },
                }),
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(200.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;
        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));

        assert_eq!(reward_assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        let first_reward_assignment = reward_assignments.first().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments.last().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
            specification: Some(Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: None,
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 100.0,
                        upper_usd_target: 200.0,
                    },
                }),
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(250.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;
        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));

        assert_eq!(reward_assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        let first_reward_assignment = reward_assignments.first().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 1.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_no_measurements_multiple_rewards(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
            specification: Some(Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: None,
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 0.0,
                        upper_usd_target: 100.0,
                    },
                }),
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, None).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 4);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "1500000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "500000".parse().unwrap());

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_multiple_rewards(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
            specification: Some(Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: None,
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 0.0,
                        upper_usd_target: 100.0,
                    },
                }),
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 6);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let recoverable_reward_assignment_1 = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment_1.account, Address::ZERO);
        assert_eq!(
            recoverable_reward_assignment_1.token_address,
            reward_token_1
        );
        assert_eq!(
            recoverable_reward_assignment_1.amount,
            "5000000000000000000".parse().unwrap()
        );

        let recoverable_reward_assignment_2 = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment_2.account, Address::ZERO);
        assert_eq!(
            recoverable_reward_assignment_2.token_address,
            reward_token_2
        );
        assert_eq!(
            recoverable_reward_assignment_2.amount,
            "1000000".parse().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "3750000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "750000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "1250000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "250000".parse().unwrap());

        assert_eq!(kpi_measurement.unwrap().percentage, 0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements_multiple_rewards(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
            specification: Some(Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: Some(0.5),
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 0.0,
                        upper_usd_target: 100.0,
                    },
                }),
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, None).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 4);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "1500000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "500000".parse().unwrap());

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements_multiple_review(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
            specification: Some(Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: Some(0.5),
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 0.0,
                        upper_usd_target: 100.0,
                    },
                }),
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 6);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(
            first_recoverable_reward_assignment.token_address,
            reward_token_1
        );
        assert_eq!(
            first_recoverable_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let second_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(
            second_recoverable_reward_assignment.token_address,
            reward_token_2
        );
        assert_eq!(
            second_recoverable_reward_assignment.amount,
            "500000".parse().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "5625000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "1125000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "1875000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "375000".parse().unwrap());

        assert_eq!(kpi_measurement.unwrap().percentage, 0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound_multiple_rewards(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
            specification: Some(Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: None,
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 100.0,
                        upper_usd_target: 200.0,
                    },
                }),
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });
        assert_eq!(reward_assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(
            first_recoverable_reward_assignment.token_address,
            reward_token_1
        );
        assert_eq!(
            first_recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );

        let second_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(
            second_recoverable_reward_assignment.token_address,
            reward_token_2
        );
        assert_eq!(
            second_recoverable_reward_assignment.amount,
            "2000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, -0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound_multiple_rewards(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
            specification: Some(Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: None,
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 100.0,
                        upper_usd_target: 200.0,
                    },
                }),
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(100.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(
            first_recoverable_reward_assignment.token_address,
            reward_token_1
        );
        assert_eq!(
            first_recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );

        let second_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(
            second_recoverable_reward_assignment.token_address,
            reward_token_2
        );
        assert_eq!(
            second_recoverable_reward_assignment.amount,
            "2000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 0.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound_multiple_rewards(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
            specification: Some(Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: None,
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 100.0,
                        upper_usd_target: 200.0,
                    },
                }),
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(200.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 4);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "1500000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "500000".parse().unwrap());

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound_multiple_rewards(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
            specification: Some(Specification {
                whitelist: None,
                blacklist: None,
                kpi: Some(KpiSpecification {
                    minimum_payout_percentage: None,
                    goal: KpiGoal::RangePoolTvl {
                        lower_usd_target: 100.0,
                        upper_usd_target: 200.0,
                    },
                }),
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(250.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.assignments;
        let mut reward_assignments = match assignments {
            UpdatedAssignments::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });

        assert_eq!(reward_assignments.len(), 4);
        assert!(kpi_measurement.is_some());

        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "1500000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "500000".parse().unwrap());

        assert_eq!(kpi_measurement.unwrap().percentage, 1.5);
    }
}
