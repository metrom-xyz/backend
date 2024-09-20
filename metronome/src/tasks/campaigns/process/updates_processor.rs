use std::{collections::HashMap, sync::LazyLock};

use chrono::{NaiveDateTime, TimeDelta};
use metrom_commons::{
    traits::{CheckedSub, Signed, Zero},
    types::{
        bigdecimal::BigUintFromBigDecimalError,
        raw_specification::{KpiGoal, KpiSpecification, RawSpecification},
        Address, BigDecimal, BigInt, BigUint, BigUintFromBigIntError, Bytes, Campaign,
        OngoingRewardAssignment, Position, Reward, BD_0, BU_0,
    },
};
use thiserror::Error;

use crate::{
    db::ReadDbError,
    types::{PoolUpdate, PoolUpdatePayload, PositionUpdate, TickUpdate},
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

static BU_1_000_000: LazyLock<BigUint> = LazyLock::new(|| "1000000".parse::<BigUint>().unwrap());

#[derive(Error, Debug)]
pub enum NewCampaignUpdatesProcessorError {
    #[error("Pool tick is not set: cannot determine the amount of currently active positions")]
    NoPoolTick,
    #[error("Could not process the campaign's update period")]
    ProcessPeriod(#[source] ProcessPeriodError),
    #[error("Could not process the campaign's KPI specification")]
    ProcessKpi(#[source] ProcessKpiError),
}

#[derive(Error, Debug)]
pub enum PeriodRewardPercentageError {
    #[error("Could not get campaign's update block timestamp")]
    UndefinedUpdateBlockTimestamp,
    #[error("Could not get last update interval duration in seconds")]
    GetLastUpdateIntervalDuration(#[source] GetElapsedSecondsError),
}

#[derive(Error, Debug)]
pub enum ProcessUpdateError {
    #[error("Could not consolidate rewards")]
    ConsolidateRewards(#[source] PeriodRewardPercentageError),
    #[error("Could not process position update")]
    PositionUpdate(#[source] ProcessPositionUpdateError),
}

#[derive(Error, Debug)]
pub enum ProcessPositionUpdateError {
    #[error("Invalid delta {0}")]
    InvalidDelta(BigInt),
    #[error("Tried to burn from non existing position")]
    NegativeBurn(#[source] BigUintFromBigIntError),
    #[error("Tried to burn more than allowed on position")]
    BurnMoreThanAllowed,
}

struct DistributableReward {
    pub token: Address,
    pub initial_amount: BigUint,
    pub recoverable: BigUint,
    pub distributed: HashMap<Address, BigUint>,
}

fn process_positions(
    positions: Vec<Position>,
    current_tick: &BigInt,
) -> (BigUint, HashMap<Bytes, Position>) {
    let mut total_active_liquidity = BU_0.clone();
    let mut positions_by_id = HashMap::new();
    for position in positions.into_iter() {
        if position.is_active(current_tick) {
            total_active_liquidity += position.liquidity.clone();
        }

        positions_by_id.insert(position.id.clone(), position);
    }
    (total_active_liquidity, positions_by_id)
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
    campaign: &Campaign,
    updating_to: NaiveDateTime,
) -> Result<(NaiveDateTime, NaiveDateTime, BigUint, BigUint), ProcessPeriodError> {
    let campaign_duration = get_elapsed_seconds(campaign.from, campaign.to)
        .map_err(ProcessPeriodError::GetCampaignDuration)?;

    let updating_from = campaign.updated_at.ok_or(ProcessPeriodError::NoUpdatedAt)?;
    let updating_to = updating_to.min(campaign.to);
    let update_period_duration = get_elapsed_seconds(updating_from, updating_to)
        .map_err(ProcessPeriodError::UpdatePeriodDuration)?;

    let period_rewards_percentage =
        update_period_duration.clone() * BU_1_000_000.clone() / campaign_duration;

    Ok((
        updating_from,
        updating_to,
        update_period_duration,
        period_rewards_percentage,
    ))
}

#[derive(Error, Debug)]
pub enum ProcessKpiError {
    #[error("Could not determine KPI reached goal percentage for campaign with id")]
    ReachedGoalPercentage(#[source] ReachedGoalPercentageError),
    #[error("Could not convert minimum payout percentage from BigDecimal to BigUint")]
    ConvertMinimumPayoutPercentage(#[source] BigUintFromBigDecimalError),
}

async fn process_kpi(
    db: Db,
    chain_id: &BigUint,
    pool_address: Address,
    updating_from: NaiveDateTime,
    updating_to: NaiveDateTime,
    kpi: &KpiSpecification,
) -> Result<BigUint, ProcessKpiError> {
    let reached_percentage = reached_goal_percentage(
        db.clone(),
        &kpi.goal,
        chain_id,
        pool_address,
        updating_from,
        updating_to,
    )
    .await
    .map_err(ProcessKpiError::ReachedGoalPercentage)?;

    let minimum_payout_percentage =
        if let Some(minimum_payout_percentage) = kpi.minimum_payout_percentage {
            let minimum_payout_percentage: BigDecimal = minimum_payout_percentage.into();
            let minimum_payout_percentage =
                minimum_payout_percentage.with_scale(2) * BU_1_000_000.clone().into();
            let minimum_payout_percentage: BigUint = minimum_payout_percentage
                .try_into()
                .map_err(ProcessKpiError::ConvertMinimumPayoutPercentage)?;
            minimum_payout_percentage
        } else {
            BU_0.clone()
        };

    let kpi_bound_percentage = BU_1_000_000.clone() - minimum_payout_percentage.clone();
    let kpi_reached_percentage = kpi_bound_percentage * reached_percentage / BU_1_000_000.clone();

    Ok(minimum_payout_percentage + kpi_reached_percentage)
}

#[derive(Error, Debug)]
pub enum ReachedGoalPercentageError {
    #[error("Could not measure TVL for pool {0} on chain id {1}")]
    MeasureTvl(Address, BigUint, #[source] ReadDbError),
    #[error("Could not convert reached percentage from BigDecimal to BigUint")]
    ConvertReachedPercentage(#[source] BigUintFromBigDecimalError),
}

async fn reached_goal_percentage(
    db: Db,
    goal: &KpiGoal,
    chain_id: &BigUint,
    pool_address: Address,
    updating_from: NaiveDateTime,
    updating_to: NaiveDateTime,
) -> Result<BigUint, ReachedGoalPercentageError> {
    let percentage = match goal {
        KpiGoal::RangePoolTvl {
            lower_usd_target,
            upper_usd_target,
        } => {
            let tvl = measure_tvl(
                db.clone(),
                chain_id,
                pool_address,
                updating_from,
                updating_to,
            )
            .await
            .map_err(|err| {
                ReachedGoalPercentageError::MeasureTvl(pool_address, chain_id.clone(), err)
            })?;

            let lower_usd_target: BigDecimal = (*lower_usd_target).into();
            let upper_usd_target: BigDecimal = (*upper_usd_target).into();

            if tvl <= lower_usd_target {
                BU_0.clone()
            } else if tvl >= upper_usd_target {
                BU_1_000_000.clone()
            } else {
                let total_range = upper_usd_target - lower_usd_target.clone();
                let reached_range = tvl - lower_usd_target;
                let reached_percentage = reached_range / total_range;
                let unit_bd: BigDecimal = BU_1_000_000.clone().into();
                (reached_percentage.with_scale(2) * unit_bd)
                    .try_into()
                    .map_err(ReachedGoalPercentageError::ConvertReachedPercentage)?
            }
        }
    };

    Ok(percentage)
}

async fn measure_tvl(
    db: Db,
    chain_id: &BigUint,
    pool_address: Address,
    updating_from: NaiveDateTime,
    updating_to: NaiveDateTime,
) -> Result<BigDecimal, ReadDbError> {
    let measurements = db
        .get_pool_tvl_measurements_in_range(chain_id, pool_address, updating_from, updating_to)
        .await?;
    Ok(if measurements.is_empty() {
        BD_0.clone()
    } else {
        let measurements_amount: BigDecimal = (measurements.len() as f64).into();
        measurements
            .into_iter()
            .fold(BD_0.clone(), |sum, measurement| sum + measurement)
            / measurements_amount
    })
}

pub struct CampaignUpdatesProcessor {
    updating_to: NaiveDateTime,
    update_period_duration: BigUint,
    campaign: Campaign,
    rewards: Vec<DistributableReward>,
    current_pool_tick: BigInt,
    positions_by_id: HashMap<Bytes, Position>,
    total_active_liquidity: BigUint,
}

impl CampaignUpdatesProcessor {
    pub async fn new(
        db: Db,
        campaign: Campaign,
        specification: Option<&RawSpecification>,
        rewards: Vec<Reward>,
        positions: Vec<Position>,
        updating_to: NaiveDateTime,
    ) -> Result<Self, NewCampaignUpdatesProcessorError> {
        let current_pool_tick = campaign
            .tick
            .clone()
            .ok_or(NewCampaignUpdatesProcessorError::NoPoolTick)?;

        let (total_active_liquidity, positions_by_id) =
            process_positions(positions, &current_pool_tick);

        let (updating_from, updating_to, update_period_duration, period_rewards_percentage) =
            process_period(&campaign, updating_to)
                .map_err(NewCampaignUpdatesProcessorError::ProcessPeriod)?;

        let distributable_rewards_percentage = if let Some(kpi_specification) =
            specification.and_then(|specification| specification.kpi.as_ref())
        {
            process_kpi(
                db.clone(),
                &campaign.chain_id,
                campaign.pool_address,
                updating_from,
                updating_to,
                kpi_specification,
            )
            .await
            .map_err(NewCampaignUpdatesProcessorError::ProcessKpi)?
        } else {
            BU_1_000_000.clone()
        };

        let rewards = rewards
            .into_iter()
            .map(|reward| {
                let period_reward_amount =
                    reward.amount * period_rewards_percentage.clone() / BU_1_000_000.clone();
                let distributable_amount = period_reward_amount.clone()
                    * distributable_rewards_percentage.clone()
                    / BU_1_000_000.clone();
                let recoverable_amount = period_reward_amount - distributable_amount.clone();

                DistributableReward {
                    token: reward.token_address,
                    initial_amount: distributable_amount,
                    recoverable: recoverable_amount,
                    distributed: HashMap::new(),
                }
            })
            .collect::<Vec<DistributableReward>>();

        Ok(Self {
            updating_to,
            campaign,
            update_period_duration,
            rewards,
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
    ) -> Result<BigUint, PeriodRewardPercentageError> {
        let last_updated_at = self
            .campaign
            .updated_at
            .ok_or(PeriodRewardPercentageError::UndefinedUpdateBlockTimestamp)?;

        let update_period_duration = get_elapsed_seconds(last_updated_at, resolved_to)
            .map_err(PeriodRewardPercentageError::GetLastUpdateIntervalDuration)?;

        Ok(update_period_duration * BU_1_000_000.clone() / self.update_period_duration.clone())
    }

    fn consolidate_rewards(
        &mut self,
        timestamp: NaiveDateTime,
    ) -> Result<(), PeriodRewardPercentageError> {
        let resolved_period_to = self.resolve_period_to(timestamp);
        let period_rewards_percentage = self.period_reward_percentage(resolved_period_to)?;

        for reward in self.rewards.iter_mut() {
            let assignable_reward_amount = reward.initial_amount.clone()
                * period_rewards_percentage.clone()
                / BU_1_000_000.clone();

            if self.total_active_liquidity.is_zero() {
                reward.recoverable += assignable_reward_amount;
            } else {
                for position in self.positions_by_id.values_mut() {
                    if position.is_active(&self.current_pool_tick) {
                        let liquidity_percentage = position.liquidity.clone()
                            * BU_1_000_000.clone()
                            / self.total_active_liquidity.clone();
                        let earned = assignable_reward_amount.clone()
                            * liquidity_percentage.clone()
                            / BU_1_000_000.clone();
                        let distributed = reward
                            .distributed
                            .entry(position.owner)
                            .or_insert_with(|| BU_0.clone());
                        *distributed += earned;
                    }
                }
            }
        }

        self.campaign.updated_at = Some(resolved_period_to);

        Ok(())
    }

    pub fn process_update(&mut self, update: PoolUpdate) -> Result<(), ProcessUpdateError> {
        self.consolidate_rewards(update.timestamp)
            .map_err(ProcessUpdateError::ConsolidateRewards)?;

        match update.payload {
            PoolUpdatePayload::Position(position_update) => {
                self.process_position_update(position_update)
                    .map_err(ProcessUpdateError::PositionUpdate)?;
            }
            PoolUpdatePayload::Tick(tick_update) => {
                self.process_tick_update(tick_update);
            }
        };

        Ok(())
    }

    fn process_tick_update(&mut self, update: TickUpdate) {
        for position in self.positions_by_id.values_mut() {
            let active_pre_update = position.is_active(&self.current_pool_tick);
            let active_post_update = position.is_active(&update.new_tick);

            if active_pre_update && !active_post_update {
                self.total_active_liquidity -= position.liquidity.clone();
            } else if !active_pre_update && active_post_update {
                self.total_active_liquidity += position.liquidity.clone();
            }
        }

        self.current_pool_tick = update.new_tick;
    }

    fn process_position_update(
        &mut self,
        update: PositionUpdate,
    ) -> Result<(), ProcessPositionUpdateError> {
        if let Some(position) = self.positions_by_id.get_mut(&update.id) {
            let absolute_delta = BigUint(update.delta.abs().to_biguint().ok_or(
                ProcessPositionUpdateError::InvalidDelta(update.delta.clone()),
            )?);
            if update.delta.is_negative() {
                position.liquidity = BigUint(
                    position
                        .liquidity
                        .checked_sub(&absolute_delta)
                        .ok_or(ProcessPositionUpdateError::BurnMoreThanAllowed)?,
                );
            } else {
                position.liquidity += absolute_delta.clone();
            }

            if position.is_active(&self.current_pool_tick) {
                if update.delta.is_negative() {
                    self.total_active_liquidity -= absolute_delta;
                } else {
                    self.total_active_liquidity += absolute_delta;
                }
            }
        } else {
            let resolved_delta: BigUint = update
                .delta
                .try_into()
                .map_err(ProcessPositionUpdateError::NegativeBurn)?;

            let position = Position {
                chain_id: self.campaign.chain_id.clone(),
                campaign_id: self.campaign.id,
                id: update.id.clone(),
                owner: update.owner,
                lower_tick: update.lower_tick,
                upper_tick: update.upper_tick,
                liquidity: resolved_delta.clone(),
                direct: update.direct,
            };

            if position.is_active(&self.current_pool_tick) {
                self.total_active_liquidity += resolved_delta;
            }

            self.positions_by_id.insert(update.id, position);
        }

        Ok(())
    }

    pub fn finalize(
        mut self,
    ) -> Result<(Campaign, Vec<Position>, Vec<OngoingRewardAssignment>), PeriodRewardPercentageError>
    {
        self.consolidate_rewards(self.updating_to)?;

        let mut reward_assignments =
            HashMap::<Address, HashMap<Address, OngoingRewardAssignment>>::new();

        for reward in self.rewards.into_iter() {
            if !reward.recoverable.is_zero() {
                let assignment = reward_assignments
                    .entry(Address::zero())
                    .or_default()
                    .entry(reward.token)
                    .or_insert_with(|| OngoingRewardAssignment {
                        chain_id: self.campaign.chain_id.clone(),
                        campaign_id: self.campaign.id,
                        account: Address::zero(),
                        token_address: reward.token,
                        amount: BU_0.clone(),
                    });
                assignment.amount += reward.recoverable;
            }

            for (account, earned) in reward.distributed.into_iter() {
                if !earned.is_zero() {
                    let assignment = reward_assignments
                        .entry(account)
                        .or_default()
                        .entry(reward.token)
                        .or_insert_with(|| OngoingRewardAssignment {
                            chain_id: self.campaign.chain_id.clone(),
                            campaign_id: self.campaign.id,
                            account,
                            token_address: reward.token,
                            amount: BU_0.clone(),
                        });
                    assignment.amount += earned;
                }
            }
        }

        self.campaign.tick = Some(self.current_pool_tick);

        Ok((
            self.campaign,
            self.positions_by_id.into_values().collect(),
            reward_assignments
                .into_values()
                .flat_map(|reward_assignment_by_lp| reward_assignment_by_lp.into_values())
                .collect::<Vec<OngoingRewardAssignment>>(),
        ))
    }
}

#[derive(Error, Debug)]
pub enum GetElapsedSecondsError {
    #[error("The duration from the given from to the given to is negative")]
    Negative,
}

fn get_elapsed_seconds(
    from: NaiveDateTime,
    to: NaiveDateTime,
) -> Result<BigUint, GetElapsedSecondsError> {
    let duration = to - from;
    // let neg = dur < TimeDelta::zero();
    // let duration_seconds = to.signed_duration_since(from).num_seconds();
    if duration < TimeDelta::zero() {
        Err(GetElapsedSecondsError::Negative)
    } else {
        Ok(duration.num_seconds().into())
    }
}

#[cfg(test)]
mod test {
    use std::cmp::Ordering;

    use chrono::DateTime;
    use mockall::predicate::eq;

    use super::*;

    #[tokio::test]
    async fn test_success_no_liquidity() {
        let db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        let positions = vec![];

        let mut updater =
            CampaignUpdatesProcessor::new(db, campaign.clone(), None, rewards, positions, to)
                .await
                .unwrap();

        let owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();

        assert_eq!(reward_assignments.len(), 2);

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));

        let first_reward_assignment = reward_assignments.first().unwrap();
        assert_eq!(first_reward_assignment.campaign_id, campaign.id);
        assert_eq!(first_reward_assignment.account, Address::zero());
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "5000000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments.last().unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id);
        assert_eq!(second_reward_assignment.account, owner);
        assert_eq!(second_reward_assignment.token_address, reward_token.clone());
        assert_eq!(
            second_reward_assignment.amount,
            "5000000000000000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple() {
        let db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        let positions = vec![];

        let mut updater =
            CampaignUpdatesProcessor::new(db, campaign.clone(), None, rewards, positions, to)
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();

        assert_eq!(reward_assignments.len(), 2);

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));

        let first_reward_assignment = reward_assignments.first().unwrap();
        assert_eq!(first_reward_assignment.campaign_id, campaign.id);
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments.last().unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id);
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token.clone());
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
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        let positions = vec![];

        let mut updater =
            CampaignUpdatesProcessor::new(db, campaign.clone(), None, rewards, positions, to)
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();

        assert_eq!(reward_assignments.len(), 4);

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
        assert_eq!(first_reward_assignment.campaign_id, campaign.id);
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id);
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "1500000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.campaign_id, campaign.id);
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.campaign_id, campaign.id);
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "500000".parse().unwrap());
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_no_measurements() {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let specification = RawSpecification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: None,
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 0.0,
                    upper_usd_target: 100.0,
                },
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        let mut cloned1_db = Db::default();
        cloned1_db
            .expect_get_pool_tvl_measurements_in_range()
            .with(
                eq(campaign.chain_id.clone()),
                eq(campaign.pool_address),
                eq(campaign.from),
                eq(to),
            )
            .return_once(|_, _, _, _| Ok(vec![]));

        let mut cloned2_db = Db::default();
        cloned2_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned1_db);

        let mut cloned3_db = Db::default();
        cloned3_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned2_db);

        db.expect_clone().times(1).return_once(move || cloned3_db);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            db,
            campaign.clone(),
            Some(&specification),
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();

        assert_eq!(reward_assignments.len(), 1);

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.campaign_id, campaign.id);
        assert_eq!(recoverable_reward_assignment.account, Address::zero());
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements() {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let specification = RawSpecification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: None,
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 0.0,
                    upper_usd_target: 100.0,
                },
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        let mut cloned1_db = Db::default();
        cloned1_db
            .expect_get_pool_tvl_measurements_in_range()
            .with(
                eq(campaign.chain_id.clone()),
                eq(campaign.pool_address),
                eq(campaign.from),
                eq(to),
            )
            .return_once(|_, _, _, _| {
                // we expect the final average to be 50
                Ok(vec![BD_0.clone(), "100".parse::<BigDecimal>().unwrap()])
            });

        let mut cloned2_db = Db::default();
        cloned2_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned1_db);

        let mut cloned3_db = Db::default();
        cloned3_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned2_db);

        db.expect_clone().times(1).return_once(move || cloned3_db);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            db,
            campaign.clone(),
            Some(&specification),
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();

        assert_eq!(reward_assignments.len(), 3);

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.campaign_id, campaign.id);
        assert_eq!(recoverable_reward_assignment.account, Address::zero());
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "5000000000000000000".parse().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.campaign_id, campaign.id);
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "3750000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id);
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "1250000000000000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements() {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let specification = RawSpecification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: Some(0.5),
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 0.0,
                    upper_usd_target: 100.0,
                },
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        let mut cloned1_db = Db::default();
        cloned1_db
            .expect_get_pool_tvl_measurements_in_range()
            .with(
                eq(campaign.chain_id.clone()),
                eq(campaign.pool_address),
                eq(campaign.from),
                eq(to),
            )
            .return_once(|_, _, _, _| Ok(vec![]));

        let mut cloned2_db = Db::default();
        cloned2_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned1_db);

        let mut cloned3_db = Db::default();
        cloned3_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned2_db);

        db.expect_clone().times(1).return_once(move || cloned3_db);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            db,
            campaign.clone(),
            Some(&specification),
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();

        assert_eq!(reward_assignments.len(), 3);

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.campaign_id, campaign.id);
        assert_eq!(recoverable_reward_assignment.account, Address::zero());
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "5000000000000000000".parse().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.campaign_id, campaign.id);
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "3750000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id);
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "1250000000000000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements() {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let specification = RawSpecification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: Some(0.5),
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 0.0,
                    upper_usd_target: 100.0,
                },
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        let mut cloned1_db = Db::default();
        cloned1_db
            .expect_get_pool_tvl_measurements_in_range()
            .with(
                eq(campaign.chain_id.clone()),
                eq(campaign.pool_address),
                eq(campaign.from),
                eq(to),
            )
            .return_once(|_, _, _, _| {
                // we expect the final average to be 50
                Ok(vec![BD_0.clone(), "100".parse::<BigDecimal>().unwrap()])
            });

        let mut cloned2_db = Db::default();
        cloned2_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned1_db);

        let mut cloned3_db = Db::default();
        cloned3_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned2_db);

        db.expect_clone().times(1).return_once(move || cloned3_db);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            db,
            campaign.clone(),
            Some(&specification),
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();

        assert_eq!(reward_assignments.len(), 3);

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.campaign_id, campaign.id);
        assert_eq!(recoverable_reward_assignment.account, Address::zero());
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.campaign_id, campaign.id);
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "5625000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id);
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "1875000000000000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound(
    ) {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let specification = RawSpecification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: None,
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 100.0,
                    upper_usd_target: 200.0,
                },
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        let mut cloned1_db = Db::default();
        cloned1_db
            .expect_get_pool_tvl_measurements_in_range()
            .with(
                eq(campaign.chain_id.clone()),
                eq(campaign.pool_address),
                eq(campaign.from),
                eq(to),
            )
            .return_once(|_, _, _, _| {
                // we expect the final average to be 50
                Ok(vec![BD_0.clone(), "100".parse::<BigDecimal>().unwrap()])
            });

        let mut cloned2_db = Db::default();
        cloned2_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned1_db);

        let mut cloned3_db = Db::default();
        cloned3_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned2_db);

        db.expect_clone().times(1).return_once(move || cloned3_db);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            db,
            campaign.clone(),
            Some(&specification),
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();

        assert_eq!(reward_assignments.len(), 1);

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.campaign_id, campaign.id);
        assert_eq!(recoverable_reward_assignment.account, Address::zero());
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound(
    ) {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let specification = RawSpecification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: None,
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 100.0,
                    upper_usd_target: 200.0,
                },
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        let mut cloned1_db = Db::default();
        cloned1_db
            .expect_get_pool_tvl_measurements_in_range()
            .with(
                eq(campaign.chain_id.clone()),
                eq(campaign.pool_address),
                eq(campaign.from),
                eq(to),
            )
            .return_once(|_, _, _, _| Ok(vec!["100".parse::<BigDecimal>().unwrap()]));

        let mut cloned2_db = Db::default();
        cloned2_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned1_db);

        let mut cloned3_db = Db::default();
        cloned3_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned2_db);

        db.expect_clone().times(1).return_once(move || cloned3_db);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            db,
            campaign.clone(),
            Some(&specification),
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();

        assert_eq!(reward_assignments.len(), 1);

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.campaign_id, campaign.id);
        assert_eq!(recoverable_reward_assignment.account, Address::zero());
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound(
    ) {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let specification = RawSpecification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: None,
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 100.0,
                    upper_usd_target: 200.0,
                },
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        let mut cloned1_db = Db::default();
        cloned1_db
            .expect_get_pool_tvl_measurements_in_range()
            .with(
                eq(campaign.chain_id.clone()),
                eq(campaign.pool_address),
                eq(campaign.from),
                eq(to),
            )
            .return_once(|_, _, _, _| Ok(vec!["200".parse::<BigDecimal>().unwrap()]));

        let mut cloned2_db = Db::default();
        cloned2_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned1_db);

        let mut cloned3_db = Db::default();
        cloned3_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned2_db);

        db.expect_clone().times(1).return_once(move || cloned3_db);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            db,
            campaign.clone(),
            Some(&specification),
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();
        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));

        assert_eq!(reward_assignments.len(), 2);

        let first_reward_assignment = reward_assignments.first().unwrap();
        assert_eq!(first_reward_assignment.campaign_id, campaign.id);
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments.last().unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id);
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound(
    ) {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let specification = RawSpecification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: None,
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 100.0,
                    upper_usd_target: 200.0,
                },
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        let mut cloned1_db = Db::default();
        cloned1_db
            .expect_get_pool_tvl_measurements_in_range()
            .with(
                eq(campaign.chain_id.clone()),
                eq(campaign.pool_address),
                eq(campaign.from),
                eq(to),
            )
            .return_once(|_, _, _, _| Ok(vec!["250".parse::<BigDecimal>().unwrap()]));

        let mut cloned2_db = Db::default();
        cloned2_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned1_db);

        let mut cloned3_db = Db::default();
        cloned3_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned2_db);

        db.expect_clone().times(1).return_once(move || cloned3_db);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            db,
            campaign.clone(),
            Some(&specification),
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();
        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));

        assert_eq!(reward_assignments.len(), 2);

        let first_reward_assignment = reward_assignments.first().unwrap();
        assert_eq!(first_reward_assignment.campaign_id, campaign.id);
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_no_measurements_multiple_rewards(
    ) {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let specification = RawSpecification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: None,
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 0.0,
                    upper_usd_target: 100.0,
                },
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        let mut cloned1_db = Db::default();
        cloned1_db
            .expect_get_pool_tvl_measurements_in_range()
            .with(
                eq(campaign.chain_id.clone()),
                eq(campaign.pool_address),
                eq(campaign.from),
                eq(to),
            )
            .return_once(|_, _, _, _| Ok(vec![]));

        let mut cloned2_db = Db::default();
        cloned2_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned1_db);

        let mut cloned3_db = Db::default();
        cloned3_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned2_db);

        db.expect_clone().times(1).return_once(move || cloned3_db);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            db,
            campaign.clone(),
            Some(&specification),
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();

        assert_eq!(reward_assignments.len(), 2);

        reward_assignments.sort_by(|a, b| a.token_address.cmp(&b.token_address));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let recoverable_reward_assignment_1 = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment_1.campaign_id, campaign.id);
        assert_eq!(recoverable_reward_assignment_1.account, Address::zero());
        assert_eq!(
            recoverable_reward_assignment_1.token_address,
            reward_token_1
        );
        assert_eq!(
            recoverable_reward_assignment_1.amount,
            "10000000000000000000".parse().unwrap()
        );

        let recoverable_reward_assignment_2 = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment_2.campaign_id, campaign.id);
        assert_eq!(recoverable_reward_assignment_2.account, Address::zero());
        assert_eq!(
            recoverable_reward_assignment_2.token_address,
            reward_token_2
        );
        assert_eq!(
            recoverable_reward_assignment_2.amount,
            "2000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_multiple_rewards(
    ) {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let specification = RawSpecification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: None,
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 0.0,
                    upper_usd_target: 100.0,
                },
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        let mut cloned1_db = Db::default();
        cloned1_db
            .expect_get_pool_tvl_measurements_in_range()
            .with(
                eq(campaign.chain_id.clone()),
                eq(campaign.pool_address),
                eq(campaign.from),
                eq(to),
            )
            .return_once(|_, _, _, _| {
                // we expect the final average to be 50
                Ok(vec![BD_0.clone(), "100".parse::<BigDecimal>().unwrap()])
            });

        let mut cloned2_db = Db::default();
        cloned2_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned1_db);

        let mut cloned3_db = Db::default();
        cloned3_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned2_db);

        db.expect_clone().times(1).return_once(move || cloned3_db);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            db,
            campaign.clone(),
            Some(&specification),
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();

        assert_eq!(reward_assignments.len(), 6);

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
        assert_eq!(recoverable_reward_assignment_1.campaign_id, campaign.id);
        assert_eq!(recoverable_reward_assignment_1.account, Address::zero());
        assert_eq!(
            recoverable_reward_assignment_1.token_address,
            reward_token_1
        );
        assert_eq!(
            recoverable_reward_assignment_1.amount,
            "5000000000000000000".parse().unwrap()
        );

        let recoverable_reward_assignment_2 = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment_2.campaign_id, campaign.id);
        assert_eq!(recoverable_reward_assignment_2.account, Address::zero());
        assert_eq!(
            recoverable_reward_assignment_2.token_address,
            reward_token_2
        );
        assert_eq!(
            recoverable_reward_assignment_2.amount,
            "1000000".parse().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.campaign_id, campaign.id);
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "3750000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id);
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "750000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.campaign_id, campaign.id);
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "1250000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.campaign_id, campaign.id);
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "250000".parse().unwrap());
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements_multiple_rewards(
    ) {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let specification = RawSpecification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: Some(0.5),
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 0.0,
                    upper_usd_target: 100.0,
                },
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        let mut cloned1_db = Db::default();
        cloned1_db
            .expect_get_pool_tvl_measurements_in_range()
            .with(
                eq(campaign.chain_id.clone()),
                eq(campaign.pool_address),
                eq(campaign.from),
                eq(to),
            )
            .return_once(|_, _, _, _| Ok(vec![]));

        let mut cloned2_db = Db::default();
        cloned2_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned1_db);

        let mut cloned3_db = Db::default();
        cloned3_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned2_db);

        db.expect_clone().times(1).return_once(move || cloned3_db);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            db,
            campaign.clone(),
            Some(&specification),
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();

        assert_eq!(reward_assignments.len(), 6);

        reward_assignments.sort_by(|a, b| {
            let by_account = a.account.cmp(&b.account);
            if by_account == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                by_account
            }
        });
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_recoverable_reward_assignment.campaign_id, campaign.id);
        assert_eq!(first_recoverable_reward_assignment.account, Address::zero());
        assert_eq!(
            first_recoverable_reward_assignment.token_address,
            reward_token_1
        );
        assert_eq!(
            first_recoverable_reward_assignment.amount,
            "5000000000000000000".parse().unwrap()
        );

        let second_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(
            second_recoverable_reward_assignment.campaign_id,
            campaign.id
        );
        assert_eq!(
            second_recoverable_reward_assignment.account,
            Address::zero()
        );
        assert_eq!(
            second_recoverable_reward_assignment.token_address,
            reward_token_2
        );
        assert_eq!(
            second_recoverable_reward_assignment.amount,
            "1000000".parse().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.campaign_id, campaign.id);
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "3750000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id);
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "750000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.campaign_id, campaign.id);
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "1250000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.campaign_id, campaign.id);
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "250000".parse().unwrap());
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements_multiple_review(
    ) {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let specification = RawSpecification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: Some(0.5),
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 0.0,
                    upper_usd_target: 100.0,
                },
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        let mut cloned1_db = Db::default();
        cloned1_db
            .expect_get_pool_tvl_measurements_in_range()
            .with(
                eq(campaign.chain_id.clone()),
                eq(campaign.pool_address),
                eq(campaign.from),
                eq(to),
            )
            .return_once(|_, _, _, _| {
                // we expect the final average to be 50
                Ok(vec![BD_0.clone(), "100".parse::<BigDecimal>().unwrap()])
            });

        let mut cloned2_db = Db::default();
        cloned2_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned1_db);

        let mut cloned3_db = Db::default();
        cloned3_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned2_db);

        db.expect_clone().times(1).return_once(move || cloned3_db);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            db,
            campaign.clone(),
            Some(&specification),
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();

        assert_eq!(reward_assignments.len(), 6);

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
        assert_eq!(first_recoverable_reward_assignment.campaign_id, campaign.id);
        assert_eq!(first_recoverable_reward_assignment.account, Address::zero());
        assert_eq!(
            first_recoverable_reward_assignment.token_address,
            reward_token_1
        );
        assert_eq!(
            first_recoverable_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let second_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(
            second_recoverable_reward_assignment.campaign_id,
            campaign.id
        );
        assert_eq!(
            second_recoverable_reward_assignment.account,
            Address::zero()
        );
        assert_eq!(
            second_recoverable_reward_assignment.token_address,
            reward_token_2
        );
        assert_eq!(
            second_recoverable_reward_assignment.amount,
            "500000".parse().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.campaign_id, campaign.id);
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "5625000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id);
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "1125000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.campaign_id, campaign.id);
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "1875000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.campaign_id, campaign.id);
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "375000".parse().unwrap());
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound_multiple_rewards(
    ) {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let specification = RawSpecification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: None,
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 100.0,
                    upper_usd_target: 200.0,
                },
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        let mut cloned1_db = Db::default();
        cloned1_db
            .expect_get_pool_tvl_measurements_in_range()
            .with(
                eq(campaign.chain_id.clone()),
                eq(campaign.pool_address),
                eq(campaign.from),
                eq(to),
            )
            .return_once(|_, _, _, _| {
                // we expect the final average to be 50
                Ok(vec![BD_0.clone(), "100".parse::<BigDecimal>().unwrap()])
            });

        let mut cloned2_db = Db::default();
        cloned2_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned1_db);

        let mut cloned3_db = Db::default();
        cloned3_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned2_db);

        db.expect_clone().times(1).return_once(move || cloned3_db);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            db,
            campaign.clone(),
            Some(&specification),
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });
        assert_eq!(reward_assignments.len(), 2);

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_recoverable_reward_assignment.campaign_id, campaign.id);
        assert_eq!(first_recoverable_reward_assignment.account, Address::zero());
        assert_eq!(
            first_recoverable_reward_assignment.token_address,
            reward_token_1
        );
        assert_eq!(
            first_recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );

        let second_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(
            second_recoverable_reward_assignment.campaign_id,
            campaign.id
        );
        assert_eq!(
            second_recoverable_reward_assignment.account,
            Address::zero()
        );
        assert_eq!(
            second_recoverable_reward_assignment.token_address,
            reward_token_2
        );
        assert_eq!(
            second_recoverable_reward_assignment.amount,
            "2000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound_multiple_rewards(
    ) {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let specification = RawSpecification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: None,
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 100.0,
                    upper_usd_target: 200.0,
                },
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        let mut cloned1_db = Db::default();
        cloned1_db
            .expect_get_pool_tvl_measurements_in_range()
            .with(
                eq(campaign.chain_id.clone()),
                eq(campaign.pool_address),
                eq(campaign.from),
                eq(to),
            )
            .return_once(|_, _, _, _| Ok(vec!["100".parse::<BigDecimal>().unwrap()]));

        let mut cloned2_db = Db::default();
        cloned2_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned1_db);

        let mut cloned3_db = Db::default();
        cloned3_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned2_db);

        db.expect_clone().times(1).return_once(move || cloned3_db);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            db,
            campaign.clone(),
            Some(&specification),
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();

        assert_eq!(reward_assignments.len(), 2);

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
        assert_eq!(first_recoverable_reward_assignment.campaign_id, campaign.id);
        assert_eq!(first_recoverable_reward_assignment.account, Address::zero());
        assert_eq!(
            first_recoverable_reward_assignment.token_address,
            reward_token_1
        );
        assert_eq!(
            first_recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );

        let second_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(
            second_recoverable_reward_assignment.campaign_id,
            campaign.id
        );
        assert_eq!(
            second_recoverable_reward_assignment.account,
            Address::zero()
        );
        assert_eq!(
            second_recoverable_reward_assignment.token_address,
            reward_token_2
        );
        assert_eq!(
            second_recoverable_reward_assignment.amount,
            "2000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound_multiple_rewards(
    ) {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let specification = RawSpecification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: None,
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 100.0,
                    upper_usd_target: 200.0,
                },
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        let mut cloned1_db = Db::default();
        cloned1_db
            .expect_get_pool_tvl_measurements_in_range()
            .with(
                eq(campaign.chain_id.clone()),
                eq(campaign.pool_address),
                eq(campaign.from),
                eq(to),
            )
            .return_once(|_, _, _, _| Ok(vec!["200".parse::<BigDecimal>().unwrap()]));

        let mut cloned2_db = Db::default();
        cloned2_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned1_db);

        let mut cloned3_db = Db::default();
        cloned3_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned2_db);

        db.expect_clone().times(1).return_once(move || cloned3_db);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            db,
            campaign.clone(),
            Some(&specification),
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();

        assert_eq!(reward_assignments.len(), 4);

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
        assert_eq!(first_reward_assignment.campaign_id, campaign.id);
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id);
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "1500000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.campaign_id, campaign.id);
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.campaign_id, campaign.id);
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "500000".parse().unwrap());
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound_multiple_rewards(
    ) {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = "1".parse::<BigUint>().unwrap();

        let campaign = Campaign {
            chain_id: chain_id.clone(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            pool_address: Address::random(),
            tick: Some("0".parse().unwrap()),
            valid: true,
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let specification = RawSpecification {
            whitelist: None,
            blacklist: None,
            kpi: Some(KpiSpecification {
                minimum_payout_percentage: None,
                goal: KpiGoal::RangePoolTvl {
                    lower_usd_target: 100.0,
                    upper_usd_target: 200.0,
                },
            }),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            chain_id: chain_id.clone(),
            campaign_id: campaign.id,
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        let mut cloned1_db = Db::default();
        cloned1_db
            .expect_get_pool_tvl_measurements_in_range()
            .with(
                eq(campaign.chain_id.clone()),
                eq(campaign.pool_address),
                eq(campaign.from),
                eq(to),
            )
            .return_once(|_, _, _, _| Ok(vec!["250".parse::<BigDecimal>().unwrap()]));

        let mut cloned2_db = Db::default();
        cloned2_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned1_db);

        let mut cloned3_db = Db::default();
        cloned3_db
            .expect_clone()
            .times(1)
            .return_once(move || cloned2_db);

        db.expect_clone().times(1).return_once(move || cloned3_db);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            db,
            campaign.clone(),
            Some(&specification),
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x01".parse().unwrap(),
                    owner: first_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(PoolUpdate {
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: "0x02".parse().unwrap(),
                    owner: second_owner,
                    lower_tick: "-1".parse().unwrap(),
                    upper_tick: "1".parse().unwrap(),
                    direct: false,
                    delta: "5000000000000000000".parse().unwrap(),
                }),
            })
            .unwrap();

        let (_, _, mut reward_assignments) = updater.finalize().unwrap();

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });

        assert_eq!(reward_assignments.len(), 4);

        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.campaign_id, campaign.id);
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id);
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "1500000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.campaign_id, campaign.id);
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.campaign_id, campaign.id);
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "500000".parse().unwrap());
    }
}
