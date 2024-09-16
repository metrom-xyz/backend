use std::{
    collections::HashMap,
    ops::{Deref, DerefMut},
    sync::LazyLock,
};

use chrono::{NaiveDateTime, TimeDelta};
use metrom_commons::{
    traits::{CheckedSub, Signed, Zero},
    types::{
        raw_specification::RawSpecification, Address, BigInt, BigUint, BigUintFromBigIntError,
        Bytes, Campaign, OngoingRewardAssignment, Position, Reward,
    },
};
use thiserror::Error;

use crate::types::{PoolUpdate, PoolUpdatePayload, PositionUpdate, TickUpdate};

static MILLION_BU: LazyLock<BigUint> = LazyLock::new(|| "1000000".parse::<BigUint>().unwrap());

struct EarningPosition {
    inner: Position,
    earnings: HashMap<Address, BigUint>,
}

impl Deref for EarningPosition {
    type Target = Position;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for EarningPosition {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

impl EarningPosition {
    pub fn new(position: Position) -> Self {
        Self {
            inner: position,
            earnings: HashMap::new(),
        }
    }

    pub fn increase_earning(&mut self, reward_token: Address, delta: BigUint) {
        if delta.is_zero() {
            return;
        }
        let earning = self
            .earnings
            .entry(reward_token)
            .or_insert_with(BigUint::zero);
        *earning = earning.clone() + delta;
    }

    pub fn final_state(self) -> (Position, HashMap<Address, BigUint>) {
        (self.inner, self.earnings)
    }
}

struct RecoverableReward {
    inner: Reward,
    recoverable: BigUint,
}

impl Deref for RecoverableReward {
    type Target = Reward;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl RecoverableReward {
    pub fn new(reward: Reward) -> Self {
        Self {
            inner: reward,
            recoverable: BigUint::zero(),
        }
    }

    pub fn increase_recoverable(&mut self, delta: BigUint) {
        self.recoverable += delta;
    }

    pub fn final_state(self) -> (Reward, BigUint) {
        (self.inner, self.recoverable)
    }
}

#[derive(Error, Debug)]
pub enum NewCampaignUpdatesProcessorError {
    #[error("Pool tick is not set: cannot determine the amount of currently active positions")]
    NoPoolTick,
    #[error("Could not get campaign duration in seconds")]
    GetCampaignDuration(#[source] GetElapsedSecondsError),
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

#[derive(Error, Debug)]
pub enum FinalizeError {
    #[error("Could not consolidate rewards")]
    ConsolidateRewards(#[source] PeriodRewardPercentageError),
}

pub struct CampaignUpdatesProcessor<'a> {
    campaign: Campaign,
    // TODO: use this specification in the update processor
    #[allow(dead_code)]
    specification: Option<&'a RawSpecification>,
    recoverable_rewards: Vec<RecoverableReward>,
    campaign_duration: BigUint,
    current_pool_tick: BigInt,
    earning_positions_by_id: HashMap<Bytes, EarningPosition>,
    total_active_liquidity: BigUint,
}

impl<'a> CampaignUpdatesProcessor<'a> {
    pub fn new(
        campaign: Campaign,
        specification: Option<&'a RawSpecification>,
        rewards: Vec<Reward>,
        positions: Vec<Position>,
    ) -> Result<Self, NewCampaignUpdatesProcessorError> {
        let current_pool_tick = campaign
            .tick
            .clone()
            .ok_or(NewCampaignUpdatesProcessorError::NoPoolTick)?;

        let campaign_duration = get_elapsed_seconds(campaign.from, campaign.to)
            .map_err(NewCampaignUpdatesProcessorError::GetCampaignDuration)?;

        let mut total_active_liquidity = BigUint::zero();
        let mut earning_positions_by_id = HashMap::new();
        for position in positions.into_iter() {
            if position.is_active(&current_pool_tick) {
                total_active_liquidity += position.liquidity.clone();
            }

            earning_positions_by_id.insert(position.id.clone(), EarningPosition::new(position));
        }

        let recoverable_rewards = rewards
            .into_iter()
            .map(RecoverableReward::new)
            .collect::<Vec<RecoverableReward>>();

        Ok(Self {
            campaign,
            specification,
            recoverable_rewards,
            campaign_duration,
            current_pool_tick,
            earning_positions_by_id,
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

        Ok(update_period_duration * MILLION_BU.clone() / self.campaign_duration.clone())
    }

    pub fn mark_period_as_recoverable(
        mut self,
        timestamp: NaiveDateTime,
    ) -> Result<(Campaign, Vec<Position>, Vec<OngoingRewardAssignment>), PeriodRewardPercentageError>
    {
        let resolved_period_to = self.resolve_period_to(timestamp);
        let period_rewards_percentage = self.period_reward_percentage(resolved_period_to)?;

        let mut ongoing_reward_assignments = vec![];
        for recoverable_reward in self.recoverable_rewards.into_iter() {
            let recoverable_amount = recoverable_reward.amount.clone()
                * period_rewards_percentage.clone()
                / MILLION_BU.clone();

            let (reward, recoverable) = recoverable_reward.final_state();

            if !recoverable.is_zero() {
                ongoing_reward_assignments.push(OngoingRewardAssignment {
                    chain_id: self.campaign.chain_id.clone(),
                    campaign_id: self.campaign.id,
                    account: Address::zero(),
                    token_address: reward.token_address,
                    amount: recoverable_amount,
                });
            }
        }

        self.campaign.updated_at = Some(resolved_period_to);

        Ok((
            self.campaign,
            self.earning_positions_by_id
                .into_values()
                .map(|position| position.inner)
                .collect(),
            ongoing_reward_assignments,
        ))
    }

    fn consolidate_rewards(
        &mut self,
        timestamp: NaiveDateTime,
    ) -> Result<(), PeriodRewardPercentageError> {
        let resolved_period_to = self.resolve_period_to(timestamp);
        let period_rewards_percentage = self.period_reward_percentage(resolved_period_to)?;

        for recoverable_reward in self.recoverable_rewards.iter_mut() {
            let assignable_reward_amount = recoverable_reward.amount.clone()
                * period_rewards_percentage.clone()
                / MILLION_BU.clone();

            if self.total_active_liquidity.is_zero() {
                recoverable_reward.increase_recoverable(assignable_reward_amount);
            } else {
                for earning_position in self.earning_positions_by_id.values_mut() {
                    if earning_position.is_active(&self.current_pool_tick) {
                        let liquidity_percentage = earning_position.liquidity.clone()
                            * MILLION_BU.clone()
                            / self.total_active_liquidity.clone();
                        let earned_reward = assignable_reward_amount.clone()
                            * liquidity_percentage.clone()
                            / MILLION_BU.clone();
                        earning_position
                            .increase_earning(recoverable_reward.token_address, earned_reward)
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
        for earning_position in self.earning_positions_by_id.values_mut() {
            let active_pre_update = earning_position.is_active(&self.current_pool_tick);
            let active_post_update = earning_position.is_active(&update.new_tick);

            if active_pre_update && !active_post_update {
                self.total_active_liquidity -= earning_position.liquidity.clone();
            } else if !active_pre_update && active_post_update {
                self.total_active_liquidity += earning_position.liquidity.clone();
            }
        }

        self.current_pool_tick = update.new_tick;
    }

    fn process_position_update(
        &mut self,
        update: PositionUpdate,
    ) -> Result<(), ProcessPositionUpdateError> {
        if let Some(earning_position) = self.earning_positions_by_id.get_mut(&update.id) {
            let absolute_delta = BigUint(update.delta.abs().to_biguint().ok_or(
                ProcessPositionUpdateError::InvalidDelta(update.delta.clone()),
            )?);
            if update.delta.is_negative() {
                earning_position.liquidity = BigUint(
                    earning_position
                        .liquidity
                        .checked_sub(&absolute_delta)
                        .ok_or(ProcessPositionUpdateError::BurnMoreThanAllowed)?,
                );
            } else {
                earning_position.liquidity += absolute_delta.clone();
            }

            if earning_position.is_active(&self.current_pool_tick) {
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

            let earning_position = EarningPosition::new(Position {
                chain_id: self.campaign.chain_id.clone(),
                campaign_id: self.campaign.id,
                id: update.id.clone(),
                owner: update.owner,
                lower_tick: update.lower_tick,
                upper_tick: update.upper_tick,
                liquidity: resolved_delta.clone(),
                direct: update.direct,
            });

            if earning_position.is_active(&self.current_pool_tick) {
                self.total_active_liquidity += resolved_delta;
            }

            self.earning_positions_by_id
                .insert(update.id, earning_position);
        }

        Ok(())
    }

    pub fn finalize(
        mut self,
        timestamp: NaiveDateTime,
    ) -> Result<(Campaign, Vec<Position>, Vec<OngoingRewardAssignment>), FinalizeError> {
        self.consolidate_rewards(timestamp)
            .map_err(FinalizeError::ConsolidateRewards)?;

        let mut updated_positions = vec![];
        let mut reward_assignments_by_lp =
            HashMap::<Address, HashMap<Address, OngoingRewardAssignment>>::new();

        for earning_position in self.earning_positions_by_id.into_values() {
            let (position, earnings) = earning_position.final_state();

            for (reward_token, earned) in earnings.into_iter() {
                let assignment = reward_assignments_by_lp
                    .entry(position.owner)
                    .or_default()
                    .entry(reward_token)
                    .or_insert_with(|| OngoingRewardAssignment {
                        chain_id: self.campaign.chain_id.clone(),
                        campaign_id: self.campaign.id,
                        account: position.owner,
                        token_address: reward_token,
                        amount: BigUint::zero(),
                    });
                assignment.amount += earned;
            }

            updated_positions.push(position);
        }

        for recoverable_reward in self.recoverable_rewards.into_iter() {
            let (reward, recoverable) = recoverable_reward.final_state();

            if !recoverable.is_zero() {
                let assignment = reward_assignments_by_lp
                    .entry(Address::zero())
                    .or_default()
                    .entry(reward.token_address)
                    .or_insert_with(|| OngoingRewardAssignment {
                        chain_id: self.campaign.chain_id.clone(),
                        campaign_id: self.campaign.id,
                        account: Address::zero(),
                        token_address: reward.token_address,
                        amount: BigUint::zero(),
                    });
                assignment.amount += recoverable;
            }
        }

        self.campaign.tick = Some(self.current_pool_tick);

        Ok((
            self.campaign,
            updated_positions,
            reward_assignments_by_lp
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

    #[test]
    fn test_success_no_liquidity() {
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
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
            CampaignUpdatesProcessor::new(campaign.clone(), None, rewards, positions).unwrap();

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

        let (_, _, mut reward_assignments) = updater
            .finalize(DateTime::from_timestamp(10, 0).unwrap().naive_utc())
            .unwrap();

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

    #[test]
    fn test_success_multiple() {
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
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
            CampaignUpdatesProcessor::new(campaign.clone(), None, rewards, positions).unwrap();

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

        let (_, _, mut reward_assignments) = updater
            .finalize(DateTime::from_timestamp(10, 0).unwrap().naive_utc())
            .unwrap();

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

    #[test]
    fn test_success_multiple_rewards() {
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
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
            CampaignUpdatesProcessor::new(campaign.clone(), None, rewards, positions).unwrap();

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

        let (_, _, mut reward_assignments) = updater
            .finalize(DateTime::from_timestamp(10, 0).unwrap().naive_utc())
            .unwrap();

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
