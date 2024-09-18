use std::{collections::HashMap, sync::LazyLock};

use chrono::{NaiveDateTime, TimeDelta};
use metrom_commons::{
    traits::{CheckedSub, Signed, Zero},
    types::{
        bigdecimal::BigUintFromBigDecimalError,
        raw_specification::{KpiGoal, RawSpecification},
        Address, BigDecimal, BigInt, BigUint, BigUintFromBigIntError, Bytes, Campaign,
        OngoingRewardAssignment, Position, Reward, BU_0,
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
    #[error("Could not get TVL measurements from the database")]
    GetTvlMeasurements(#[source] ReadDbError),
    #[error("Could not convert missing goal percentage to required format")]
    ConvertMissingGoalPercentage(#[source] BigUintFromBigDecimalError),
    #[error("Could not convert minimum payout percentage to required format")]
    ConvertMinimumPayoutPercentage(#[source] BigUintFromBigDecimalError),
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
) -> Result<(NaiveDateTime, BigUint, BigUint), ProcessPeriodError> {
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
        update_period_duration,
        period_rewards_percentage,
    ))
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
    pub async fn new<'a>(
        db: Db,
        campaign: Campaign,
        specification: Option<&'a RawSpecification>,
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

        let (updating_from, update_period_duration, period_rewards_percentage) =
            process_period(&campaign, updating_to)
                .map_err(NewCampaignUpdatesProcessorError::ProcessPeriod)?;

        let recoverable_percentage = if let Some(kpi) =
            specification.and_then(|specification| specification.kpi.as_ref())
        {
            let recoverable_percentage = match kpi.goal {
                KpiGoal::RangePoolTvl {
                    lower_usd_target,
                    upper_usd_target,
                } => {
                    let measurements = db
                        .get_pool_tvl_measurements_in_range(
                            &campaign.chain_id,
                            campaign.pool_address,
                            updating_from,
                            updating_to,
                        )
                        .await
                        .map_err(NewCampaignUpdatesProcessorError::GetTvlMeasurements)?;
                    let measurements_amount: f64 = measurements.len() as f64;
                    if measurements_amount == 0.0 {
                        // if we have no measurements for the period we mark all the rewards
                        // as recoverable
                        BU_1_000_000.clone()
                    } else {
                        let measurement = measurements
                            .into_iter()
                            .fold(0.0, |sum, measurement| sum + measurement)
                            / measurements_amount;

                        if measurement <= lower_usd_target {
                            // mark 100% of the rewards as recoverable
                            BU_1_000_000.clone()
                        } else if measurement >= upper_usd_target {
                            // mark 0% of the rewards as recoverable
                            BU_0.clone()
                        } else {
                            let total_range = upper_usd_target - lower_usd_target;
                            let missing_range = total_range - (measurement - lower_usd_target);
                            let missing_percentage: BigDecimal =
                                (missing_range / total_range).into();
                            let unit_bd: BigDecimal = BU_1_000_000.clone().into();
                            (missing_percentage.with_scale(2) * unit_bd)
                                .try_into()
                                .map_err(
                                    NewCampaignUpdatesProcessorError::ConvertMissingGoalPercentage,
                                )?
                        }
                    }
                }
            };

            let minimum_payout_percentage = if let Some(minimum_payout_percentage) =
                kpi.minimum_payout_percentage
            {
                let minimum_payout_percentage: BigDecimal = minimum_payout_percentage.into();
                let minimum_payout_percentage =
                    minimum_payout_percentage.with_scale(2) * BU_1_000_000.clone().into();
                let minimum_payout_percentage: BigUint = minimum_payout_percentage
                    .try_into()
                    .map_err(NewCampaignUpdatesProcessorError::ConvertMinimumPayoutPercentage)?;
                minimum_payout_percentage
            } else {
                BU_0.clone()
            };

            (BU_1_000_000.clone() - minimum_payout_percentage) * recoverable_percentage
                / BU_1_000_000.clone()
        } else {
            BU_0.clone()
        };

        let rewards = rewards
            .into_iter()
            .map(|reward| {
                let raw_reward_amount =
                    reward.amount * period_rewards_percentage.clone() / BU_1_000_000.clone();
                let recoverable_amount = raw_reward_amount.clone() * recoverable_percentage.clone()
                    / BU_1_000_000.clone();
                let distributable_amount = raw_reward_amount - recoverable_amount.clone();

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
        assert_eq!(first_reward_assignment.campaign_id, campaign.id.clone());
        assert_eq!(first_reward_assignment.account, Address::zero());
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "5000000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments.last().unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id.clone());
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
        assert_eq!(first_reward_assignment.campaign_id, campaign.id.clone());
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments.last().unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id.clone());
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
        assert_eq!(first_reward_assignment.campaign_id, campaign.id.clone());
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id.clone());
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "1500000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.campaign_id, campaign.id.clone());
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.campaign_id, campaign.id.clone());
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "500000".parse().unwrap());
    }
}
