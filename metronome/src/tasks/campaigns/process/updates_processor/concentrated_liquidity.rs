use std::{collections::HashMap, sync::Arc};

use alloy::primitives::{Address, BigIntConversionError, Bytes, I256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::merkle_tree::RewardAssignment;
use thiserror::Error;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;
use crate::{
    db::{
        campaigns::{
            KpiMeasurement, PointAssignment, Position, ProcessableCampaign, Reward,
            UpdatedAssignments,
        },
        ReadDbError,
    },
    types::{ConcentratedPoolUpdatePayload, PoolUpdate},
};

use super::{
    f64_to_scaled_u256, f64_to_u256, get_elapsed_seconds, process_kpi, process_period,
    DistributablePoints, DistributableReward, FinalizedUpdatesBundle, PeriodRewardPercentageError,
    ProcessPeriodError, ONE_MILLION,
};

fn price_to_tick(price: f64) -> Result<I256, BigIntConversionError> {
    let tick = (price.ln() / 1.0001f64.ln()).round() as i128;
    tick.try_into()
}

fn process_incentivized_tick_range(
    campaign: &ProcessableCampaign,
) -> Result<Option<(I256, I256)>, BigIntConversionError> {
    let range = if let Some(price_range) = campaign
        .specification
        .as_ref()
        .and_then(|specification| specification.price_range.as_ref())
    {
        Some((
            price_to_tick(price_range.from)?,
            price_to_tick(price_range.to)?,
        ))
    } else {
        None
    };

    Ok(range)
}

#[derive(Error, Debug)]
pub enum ActiveLiquidityMultiplierError {
    #[error("Could not compute tick range")]
    ComputeTickRange(#[source] BigIntConversionError),
}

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
    pub fn active_liquidity_multiplier(
        &self,
        incentivized_range: &Option<(I256, I256)>,
        tick: I256,
    ) -> Result<U256, ActiveLiquidityMultiplierError> {
        if let Some((range_from, range_to)) = incentivized_range {
            let lower_bound = *range_from.max(&self.lower_tick);
            let upper_bound = *range_to.min(&self.upper_tick);

            let intersecting_range: U256 = (upper_bound - lower_bound)
                .try_into()
                .map_err(ActiveLiquidityMultiplierError::ComputeTickRange)?;

            let full_range: U256 = (self.upper_tick - self.lower_tick)
                .try_into()
                .map_err(ActiveLiquidityMultiplierError::ComputeTickRange)?;

            Ok(intersecting_range * ONE_MILLION / full_range)
        } else if self.lower_tick <= tick && self.upper_tick >= tick {
            Ok(ONE_MILLION)
        } else {
            Ok(U256::ZERO)
        }
    }

    pub fn active_liquidity(
        &self,
        incentivized_range: &Option<(I256, I256)>,
        tick: I256,
    ) -> Result<Option<U256>, ActiveLiquidityMultiplierError> {
        let multiplier = self.active_liquidity_multiplier(incentivized_range, tick)?;
        let active_liquidity = self.liquidity * multiplier / ONE_MILLION;
        Ok(if active_liquidity.is_zero() {
            None
        } else {
            Some(active_liquidity)
        })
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
    #[error("Could not get active liquidity for concentrated liquidity position")]
    GetActiveLiquidity(#[source] ActiveLiquidityMultiplierError),
    #[error("Could not process the campaign's update period")]
    ProcessPeriod(#[source] ProcessPeriodError),
    #[error("Could not process incentivized tick range")]
    ProcessIncentivizedTickRange(#[source] BigIntConversionError),
    #[error("Could not process the campaign's KPI specification")]
    ProcessKpi(#[source] ReadDbError),
}

#[derive(Error, Debug)]
pub enum ConsolidateRewardsError {
    #[error("Could not calculate period rewards percentage")]
    PeriodRewardPercentage(#[source] PeriodRewardPercentageError),
    #[error("Could not get active liquidity for concentrated liquidity position")]
    GetActiveLiquidity(#[source] ActiveLiquidityMultiplierError),
}

#[derive(Error, Debug)]
pub enum ProcessUpdateError {
    #[error("Could not consolidate rewards")]
    ConsolidateRewards(#[source] ConsolidateRewardsError),
    #[error("Could not process position update")]
    PositionUpdate(#[source] ProcessPositionUpdateError),
    #[error("Could not process tick update")]
    TickUpdate(#[source] ActiveLiquidityMultiplierError),
}

#[derive(Error, Debug)]
pub enum ProcessPositionUpdateError {
    #[error("Could not get active liquidity for concentrated liquidity position")]
    GetActiveLiquidityMultiplier(#[source] ActiveLiquidityMultiplierError),
    #[error("Invalid delta {0}")]
    InvalidDelta(I256, #[source] BigIntConversionError),
    #[error("Tried to burn from non existing position")]
    NegativeBurn(#[source] BigIntConversionError),
    #[error("Tried to burn more than allowed on position")]
    BurnMoreThanAllowed,
}

pub struct ConcentratedLiquidityUpdatesProcessor {
    kpi_measurement: Option<KpiMeasurement>,
    incentivized_tick_range: Option<(I256, I256)>,
    updating_to: NaiveDateTime,
    update_period_duration: U256,
    campaign: ProcessableCampaign,
    rewards: Vec<DistributableReward>,
    points: Option<DistributablePoints>,
    current_pool_tick: I256,
    positions_by_id: HashMap<Bytes, ConcentratedPosition>,
    total_active_liquidity: U256,
}

impl ConcentratedLiquidityUpdatesProcessor {
    pub async fn new(
        chain_id: i32,
        db: Arc<Db>,
        campaign: ProcessableCampaign,
        rewards: Vec<Reward>,
        positions: Vec<Position>,
        updating_to: NaiveDateTime,
    ) -> Result<Self, NewConcentratedLiquidityUpdatesProcessorError> {
        let current_pool_tick = campaign
            .tick
            .ok_or(NewConcentratedLiquidityUpdatesProcessorError::NoPoolTick)?;

        let incentivized_tick_range = process_incentivized_tick_range(&campaign)
            .map_err(NewConcentratedLiquidityUpdatesProcessorError::ProcessIncentivizedTickRange)?;

        let mut total_active_liquidity = U256::ZERO;
        let mut positions_by_id = HashMap::new();
        for position in positions.into_iter() {
            let position: ConcentratedPosition = position
                .try_into()
                .map_err(NewConcentratedLiquidityUpdatesProcessorError::ConvertPosition)?;

            if let Some(active_liquidity) = position
                .active_liquidity(&incentivized_tick_range, current_pool_tick)
                .map_err(NewConcentratedLiquidityUpdatesProcessorError::GetActiveLiquidity)?
            {
                total_active_liquidity += &active_liquidity
            }

            positions_by_id.insert(position.id.clone(), position);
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
                campaign.pool_address,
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

        let rewards = rewards
            .into_iter()
            .map(|reward| {
                let period_reward_amount = reward.amount * period_rewards_percentage / ONE_MILLION;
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
            .collect::<Vec<DistributableReward>>();

        let points = campaign.points.map(|points| DistributablePoints {
            amount: points,
            distributed: HashMap::new(),
        });

        Ok(Self {
            kpi_measurement,
            incentivized_tick_range,
            updating_to,
            campaign,
            update_period_duration: f64_to_u256(update_period_duration),
            rewards,
            points,
            current_pool_tick,
            positions_by_id,
            total_active_liquidity,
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
    ) -> Result<(), ConsolidateRewardsError> {
        let resolved_period_to = self.resolve_period_to(timestamp);
        let period_rewards_percentage = self
            .period_reward_percentage(resolved_period_to)
            .map_err(ConsolidateRewardsError::PeriodRewardPercentage)?;

        if let Some(points) = &mut self.points {
            let assignable_points_amount = points.amount * period_rewards_percentage / ONE_MILLION;

            if !self.total_active_liquidity.is_zero() {
                for position in self.positions_by_id.values_mut() {
                    if let Some(active_liquidity) = position
                        .active_liquidity(&self.incentivized_tick_range, self.current_pool_tick)
                        .map_err(ConsolidateRewardsError::GetActiveLiquidity)?
                    {
                        let liquidity_percentage =
                            active_liquidity * ONE_MILLION / self.total_active_liquidity;
                        let earned = assignable_points_amount * liquidity_percentage / ONE_MILLION;
                        let distributed = points
                            .distributed
                            .entry(position.owner)
                            .or_insert_with(|| U256::ZERO);
                        *distributed += earned;
                    }
                }
            }
        } else {
            for reward in self.rewards.iter_mut() {
                let assignable_reward_amount =
                    reward.initial_amount * period_rewards_percentage / ONE_MILLION;

                if self.total_active_liquidity.is_zero() {
                    reward.recoverable += assignable_reward_amount;
                } else {
                    for position in self.positions_by_id.values_mut() {
                        if let Some(active_liquidity) = position
                            .active_liquidity(&self.incentivized_tick_range, self.current_pool_tick)
                            .map_err(ConsolidateRewardsError::GetActiveLiquidity)?
                        {
                            let liquidity_percentage =
                                active_liquidity * ONE_MILLION / self.total_active_liquidity;
                            let earned =
                                assignable_reward_amount * liquidity_percentage / ONE_MILLION;
                            let distributed = reward
                                .distributed
                                .entry(position.owner)
                                .or_insert_with(|| U256::ZERO);
                            *distributed += earned;
                        }
                    }
                }
            }
        }

        self.campaign.updated_at = Some(resolved_period_to);

        Ok(())
    }

    pub fn process_update(
        &mut self,
        update: PoolUpdate<ConcentratedPoolUpdatePayload>,
    ) -> Result<(), ProcessUpdateError> {
        self.consolidate_rewards(update.timestamp)
            .map_err(ProcessUpdateError::ConsolidateRewards)?;

        match update.payload {
            ConcentratedPoolUpdatePayload::Position {
                id,
                owner,
                lower_tick,
                upper_tick,
                direct,
                delta,
            } => {
                self.process_position_update(id, owner, lower_tick, upper_tick, direct, delta)
                    .map_err(ProcessUpdateError::PositionUpdate)?;
            }
            ConcentratedPoolUpdatePayload::Tick(new_tick) => {
                self.process_tick_update(new_tick)
                    .map_err(ProcessUpdateError::TickUpdate)?;
            }
        };

        Ok(())
    }

    fn process_tick_update(
        &mut self,
        new_tick: I256,
    ) -> Result<(), ActiveLiquidityMultiplierError> {
        for position in self.positions_by_id.values_mut() {
            let active_pre_update =
                position.active_liquidity(&self.incentivized_tick_range, self.current_pool_tick)?;
            let active_post_update =
                position.active_liquidity(&self.incentivized_tick_range, new_tick)?;

            match (active_pre_update, active_post_update) {
                (Some(liquidity), None) => {
                    // active liquidity is not there anymore after the tick update
                    self.total_active_liquidity -= liquidity;
                }
                (None, Some(liquidity)) => {
                    // liquidity became active after the tick update
                    self.total_active_liquidity += liquidity;
                }
                _ => {}
            };
        }

        self.current_pool_tick = new_tick;

        Ok(())
    }

    fn process_position_update(
        &mut self,
        id: Bytes,
        owner: Address,
        lower_tick: I256,
        upper_tick: I256,
        direct: bool,
        delta: I256,
    ) -> Result<(), ProcessPositionUpdateError> {
        if let Some(position) = self.positions_by_id.get_mut(&id) {
            let absolute_delta: U256 = delta
                .abs()
                .try_into()
                .map_err(|err| ProcessPositionUpdateError::InvalidDelta(delta, err))?;
            if delta.is_negative() {
                position.liquidity = position
                    .liquidity
                    .checked_sub(absolute_delta)
                    .ok_or(ProcessPositionUpdateError::BurnMoreThanAllowed)?;
            } else {
                position.liquidity += absolute_delta;
            }

            let active_liquidity_multiplier = position
                .active_liquidity_multiplier(&self.incentivized_tick_range, self.current_pool_tick)
                .map_err(ProcessPositionUpdateError::GetActiveLiquidityMultiplier)?;

            if !active_liquidity_multiplier.is_zero() {
                let scaled_delta = absolute_delta * active_liquidity_multiplier / ONE_MILLION;
                if delta.is_negative() {
                    self.total_active_liquidity -= scaled_delta;
                } else {
                    self.total_active_liquidity += scaled_delta;
                }
            }
        } else {
            let resolved_delta: U256 = delta
                .try_into()
                .map_err(ProcessPositionUpdateError::NegativeBurn)?;

            let position = ConcentratedPosition {
                id: id.clone(),
                owner,
                liquidity: resolved_delta,
                direct,
                lower_tick,
                upper_tick,
            };

            let active_liquidity_multiplier = position
                .active_liquidity_multiplier(&self.incentivized_tick_range, self.current_pool_tick)
                .map_err(ProcessPositionUpdateError::GetActiveLiquidityMultiplier)?;

            let scaled_delta = resolved_delta * active_liquidity_multiplier / ONE_MILLION;

            if !scaled_delta.is_zero() {
                self.total_active_liquidity += scaled_delta;
            }

            self.positions_by_id.insert(id, position);
        }

        Ok(())
    }

    pub fn finalize(mut self) -> Result<FinalizedUpdatesBundle, ConsolidateRewardsError> {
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

        self.campaign.tick = Some(self.current_pool_tick);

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

// TODO: finish migrating the tests to the new macro

#[cfg(test)]
mod test {
    use super::*;

    use std::cmp::Ordering;

    use alloy::primitives::B256;
    use chrono::DateTime;
    use metrom_commons::types::{
        amm::Amm,
        specification::{KpiGoal, KpiSpecification, PriceRange, Specification},
    };

    use crate::test_updates_processor_scenario;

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

    #[test]
    fn test_price_to_tick() {
        assert_eq!(price_to_tick(1.0).unwrap(), "0".parse().unwrap());
        assert_eq!(price_to_tick(101.29).unwrap(), "46182".parse().unwrap());
        assert_eq!(price_to_tick(0.001).unwrap(), "-69081".parse().unwrap());
    }

    #[tokio::test]
    async fn test_success_no_liquidity() {
        let reward_token_address = Address::random();
        let owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: None::<U256>,
                specification: None
            },
            positions: [],
            rewards: [
                {
                    token_address: reward_token_address,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: None,
            updates: [
                // simulate a position creation at second 5 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: Bytes::new(),
                        owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false
                    }
                }
            ],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_assignments: {
                    length: 2,
                    matches: [
                        {
                            account: Address::ZERO,
                            token_address: reward_token_address,
                            amount: "5000000000000000000".parse().unwrap()
                        },
                        {
                            account: owner,
                            token_address: reward_token_address,
                            amount: "5000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_assignments: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_no_liquidity_points() {
        let owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: Some("10000000000000000000".parse::<U256>().unwrap()),
                specification: None
            },
            positions: [],
            rewards: [],
            mocked_average_tvl: None,
            updates: [
                // simulate a position creation at second 5 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: Bytes::new(),
                        owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_assignments: {
                    length: 0,
                    matches: []
                },
                points_assignments: {
                    length: 1,
                    matches: [{
                        account: owner,
                        amount: "5000000000000000000".parse().unwrap()
                    }]
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: None::<U256>,
                specification: None
            },
            positions: [],
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_assignments: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_assignments: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_points() {
        let reward_token = Address::random();
        let first_owner = Address::random();
        let second_owner = Address::random();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: Some("10000000000000000000".parse::<U256>().unwrap()),
                specification: None
            },
            positions: [],
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_assignments: {
                    length: 0,
                    matches: []
                },
                points_assignments: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_rewards() {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: None::<U256>,
                specification: None
            },
            positions: [],
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_assignments: {
                    length: 4,
                    matches: [
                        {
                            account: first_owner,
                            token_address: first_reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: second_reward_token,
                            amount: "1500000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: first_reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: second_reward_token,
                            amount: "500000".parse().unwrap()
                        }
                    ]
                },
                points_assignments: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_no_measurements() {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: None::<U256>,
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
                    price_range: None,
                })
            },
            positions: [],
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(None),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(1.0),
                rewards_assignments: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_assignments: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements() {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: None::<U256>,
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
                    price_range: None,
                })
            },
            positions: [],
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(50.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(0.5),
                rewards_assignments: {
                    length: 3,
                    matches: [
                        {
                            account: Address::ZERO,
                            token_address: reward_token,
                            amount: "5000000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "3750000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "1250000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_assignments: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements() {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: None::<U256>,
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
                    price_range: None,
                })
            },
            positions: [],
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(None),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(1.0),
                rewards_assignments: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_assignments: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements() {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: None::<U256>,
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
                    price_range: None,
                })
            },
            positions: [],
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(50.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(0.5),
                rewards_assignments: {
                    length: 3,
                    matches: [
                        {
                            account: Address::ZERO,
                            token_address: reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "5625000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "1875000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_assignments: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound(
    ) {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: None::<U256>,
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
                    price_range: None,
                })
            },
            positions: [],
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(50.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(-0.5),
                rewards_assignments: {
                    length: 1,
                    matches: [
                        {
                            account: Address::ZERO,
                            token_address: reward_token,
                            amount: "10000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_assignments: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound(
    ) {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: None::<U256>,
                specification:  Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: Some(KpiSpecification {
                        minimum_payout_percentage: None,
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 100.0,
                            upper_usd_target: 200.0,
                        },
                    }),
                    price_range: None,
                })
            },
            positions: [],
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(200.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(1.0),
                rewards_assignments: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_assignments: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound(
    ) {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: None::<U256>,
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
                    price_range: None,
                })
            },
            positions: [],
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(200.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(1.0),
                rewards_assignments: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_assignments: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound(
    ) {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: None::<U256>,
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
                    price_range: None,
                })
            },
            positions: [],
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(250.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(1.5),
                rewards_assignments: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_assignments: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_no_measurements_multiple_rewards(
    ) {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: None::<U256>,
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: Some(KpiSpecification {
                        minimum_payout_percentage: None,
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 0.0,
                            upper_usd_target: 200.0,
                        },
                    }),
                    price_range: None,
                })
            },
            positions: [],
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(None),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(1.0),
                rewards_assignments: {
                    length: 4,
                    matches: [
                        {
                            account: first_owner,
                            token_address: first_reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: second_reward_token,
                            amount: "1500000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: first_reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: second_reward_token,
                            amount: "500000".parse().unwrap()
                        }
                    ]
                },
                points_assignments: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_multiple_rewards(
    ) {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: None::<U256>,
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
                    price_range: None,
                })
            },
            positions: [],
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(50.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(0.5),
                rewards_assignments: {
                    length: 6,
                    matches: [
                        {
                            account: Address::ZERO,
                            token_address: first_reward_token,
                            amount: "5000000000000000000".parse().unwrap()
                        },
                        {
                            account: Address::ZERO,
                            token_address: second_reward_token,
                            amount: "1000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: first_reward_token,
                            amount: "3750000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: second_reward_token,
                            amount: "750000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: first_reward_token,
                            amount: "1250000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: second_reward_token,
                            amount: "250000".parse().unwrap()
                        }
                    ]
                },
                points_assignments: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements_multiple_rewards(
    ) {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: None::<U256>,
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
                    price_range: None,
                })
            },
            positions: [],
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(None),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(1.0),
                rewards_assignments: {
                    length: 4,
                    matches: [
                        {
                            account: first_owner,
                            token_address: first_reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: second_reward_token,
                            amount: "1500000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: first_reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: second_reward_token,
                            amount: "500000".parse().unwrap()
                        }
                    ]
                },
                points_assignments: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements_multiple_review(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            dex: "amm".into(),
            amm: Amm::ConcentratedLiquidityV3,
            pool_address,
            tick: Some("0".parse().unwrap()),
            points: None,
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
                price_range: None,
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };
        rewards.push(reward_2);

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let positions = vec![];

        let mut updater = ConcentratedLiquidityUpdatesProcessor::new(
            chain_id,
            Arc::new(db),
            campaign.clone(),
            rewards,
            positions,
            to,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                payload: ConcentratedPoolUpdatePayload::Position {
                    id: Bytes::new(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    lower_tick: I256::MINUS_ONE,
                    upper_tick: I256::ONE,
                    direct: false,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: ConcentratedPoolUpdatePayload::Position {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    lower_tick: I256::MINUS_ONE,
                    upper_tick: I256::ONE,
                    direct: false,
                },
            })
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            dex: "amm".into(),
            amm: Amm::ConcentratedLiquidityV3,
            pool_address,
            tick: Some("0".parse().unwrap()),
            points: None,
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
                price_range: None,
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };
        rewards.push(reward_2);

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let positions = vec![];

        let mut updater = ConcentratedLiquidityUpdatesProcessor::new(
            chain_id,
            Arc::new(db),
            campaign.clone(),
            rewards,
            positions,
            to,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                payload: ConcentratedPoolUpdatePayload::Position {
                    id: Bytes::new(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    lower_tick: I256::MINUS_ONE,
                    upper_tick: I256::ONE,
                    direct: false,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: ConcentratedPoolUpdatePayload::Position {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    lower_tick: I256::MINUS_ONE,
                    upper_tick: I256::ONE,
                    direct: false,
                },
            })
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            dex: "amm".into(),
            amm: Amm::ConcentratedLiquidityV3,
            pool_address,
            tick: Some("0".parse().unwrap()),
            points: None,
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
                price_range: None,
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };
        rewards.push(reward_2);

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(100.0)).await;

        let positions = vec![];

        let mut updater = ConcentratedLiquidityUpdatesProcessor::new(
            chain_id,
            Arc::new(db),
            campaign.clone(),
            rewards,
            positions,
            to,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                payload: ConcentratedPoolUpdatePayload::Position {
                    id: Bytes::new(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    lower_tick: I256::MINUS_ONE,
                    upper_tick: I256::ONE,
                    direct: false,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: ConcentratedPoolUpdatePayload::Position {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    lower_tick: I256::MINUS_ONE,
                    upper_tick: I256::ONE,
                    direct: false,
                },
            })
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            dex: "amm".into(),
            amm: Amm::ConcentratedLiquidityV3,
            pool_address,
            tick: Some("0".parse().unwrap()),
            points: None,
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
                price_range: None,
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };
        rewards.push(reward_2);

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(200.0)).await;

        let positions = vec![];

        let mut updater = ConcentratedLiquidityUpdatesProcessor::new(
            chain_id,
            Arc::new(db),
            campaign.clone(),
            rewards,
            positions,
            to,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                payload: ConcentratedPoolUpdatePayload::Position {
                    id: Bytes::new(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    lower_tick: I256::MINUS_ONE,
                    upper_tick: I256::ONE,
                    direct: false,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: ConcentratedPoolUpdatePayload::Position {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    lower_tick: I256::MINUS_ONE,
                    upper_tick: I256::ONE,
                    direct: false,
                },
            })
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            dex: "amm".into(),
            amm: Amm::ConcentratedLiquidityV3,
            pool_address,
            tick: Some("0".parse().unwrap()),
            points: None,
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
                price_range: None,
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };
        rewards.push(reward_2);

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(250.0)).await;

        let positions = vec![];

        let mut updater = ConcentratedLiquidityUpdatesProcessor::new(
            chain_id,
            Arc::new(db),
            campaign.clone(),
            rewards,
            positions,
            to,
        )
        .await
        .unwrap();

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                payload: ConcentratedPoolUpdatePayload::Position {
                    id: Bytes::new(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    lower_tick: I256::MINUS_ONE,
                    upper_tick: I256::ONE,
                    direct: false,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: ConcentratedPoolUpdatePayload::Position {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    lower_tick: I256::MINUS_ONE,
                    upper_tick: I256::ONE,
                    direct: false,
                },
            })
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

    #[tokio::test]
    async fn test_success_multiple_price_range_rewards() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: None::<U256>,
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: None,
                    price_range: Some(PriceRange {
                        from: 0.999900009999, // resolves to tick -1
                        to: 1.0001 // resolves to tick 1
                    })
                })
            },
            positions: [
                // this one should have full weight as the range matches with
                // the incentivized subrange
                Position {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: Some(I256::MINUS_ONE),
                    upper_tick: Some(I256::ONE),
                    direct: Some(false),
                },
                // this one should have reduced weight due to the wide range
                Position {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: Some(<i32 as TryInto<I256>>::try_into(-10i32).unwrap()),
                    upper_tick: Some(<i32 as TryInto<I256>>::try_into(10i32).unwrap()),
                    direct: Some(false),
                }
            ],
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_assignments: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "9090900000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "909090000000000000".parse().unwrap()
                        }
                    ]
                },
                points_assignments: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_price_range_rewards_not_fully_contained_range() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: None::<U256>,
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: None,
                    price_range: Some(PriceRange {
                        from: 1.0, // resolves to tick 0
                        to: 1.0100496620928754 // resolves to tick 100
                    })
                })
            },
            positions: [
                // this position is only 50% into the range
                Position {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: Some(<i32 as TryInto<I256>>::try_into(-25i32).unwrap()),
                    upper_tick: Some(<i32 as TryInto<I256>>::try_into(25i32).unwrap()),
                    direct: Some(false),
                },
                // this position is only 75% into the range
                Position {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: Some(<i32 as TryInto<I256>>::try_into(25i32).unwrap()),
                    upper_tick: Some(<i32 as TryInto<I256>>::try_into(125i32).unwrap()),
                    direct: Some(false),
                }
            ],
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_assignments: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "4000000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "6000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_assignments: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_price_range_rewards_not_fully_contained_range_remove_event() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                amm: Amm::ConcentratedLiquidityV3,
                tick: Some("0".parse().unwrap()),
                points: None::<U256>,
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: None,
                    price_range: Some(PriceRange {
                        from: 1.0, // resolves to tick 0
                        to: 1.0100496620928754 // resolves to tick 100
                    })
                })
            },
            positions: [
                // this position is only 50% into the range
                Position {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: Some(<i32 as TryInto<I256>>::try_into(-25i32).unwrap()),
                    upper_tick: Some(<i32 as TryInto<I256>>::try_into(25i32).unwrap()),
                    direct: Some(false),
                },
                // this position is only 75% into the range
                Position {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: Some(<i32 as TryInto<I256>>::try_into(25i32).unwrap()),
                    upper_tick: Some(<i32 as TryInto<I256>>::try_into(125i32).unwrap()),
                    direct: Some(false),
                }
            ],
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [
                // simulate a full liq removal at second 5 for the second position
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: ConcentratedPoolUpdatePayload::Position {
                        id: Bytes::from_static(&[1u8]),
                        owner: second_owner,
                        delta: "-5000000000000000000".parse().unwrap(),
                        lower_tick: <i32 as TryInto<I256>>::try_into(25i32).unwrap(),
                        upper_tick: <i32 as TryInto<I256>>::try_into(125i32).unwrap(),
                        direct: false,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_assignments: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "7000000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "3000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_assignments: {
                    length: 0,
                    matches: []
                }
            }
        });
    }
}
