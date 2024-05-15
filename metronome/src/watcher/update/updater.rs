use std::{
    collections::HashMap,
    ops::{Deref, DerefMut},
};

use chrono::NaiveDateTime;
use metrom_commons::{
    Address, BigInt, BigUint, Bytes, Campaign, CampaignWithPool, OngoingRewardAssignment, Pool,
    Position, Reward,
};
use num_traits::{CheckedSub, Signed, Zero};
use thiserror::Error;

use crate::{
    types::{PoolUpdate, PoolUpdatePayload, PositionUpdate, TickUpdate},
    utils::{get_elapsed_seconds, GetElapsedSecondsError, MILLION_BIG_UINT},
};

#[derive(Error, Debug)]
pub enum IncreaseEarningError {
    #[error("Invalid reward token {0}")]
    InvalidRewardToken(Address),
}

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

    pub fn increase_earning(
        &mut self,
        reward_token: Address,
        delta: BigUint,
    ) -> Result<(), IncreaseEarningError> {
        let earning = self
            .earnings
            .entry(reward_token)
            .or_insert_with(|| BigUint::zero());
        *earning = earning.clone() + delta;
        Ok(())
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
pub enum NewCampaignStateUpdaterError {
    #[error("Pool tick is not set: cannot determine the amount of currently active positions")]
    NoPoolTick,
    #[error("Could not get campaign duration in seconds")]
    GetCampaignDuration(#[source] GetElapsedSecondsError),
}

#[derive(Error, Debug)]
pub enum ConsolidateRewardsError {
    #[error("Could not get campaign's update block timestamp")]
    UndefinedUpdateBlockTimestamp,
    #[error("Could not get last update interval duration in seconds")]
    GetLastUpdateIntervalDuration(#[source] GetElapsedSecondsError),
    #[error("Could not increase earning for token {0} in position with id {1}")]
    IncreaseEarning(Address, Bytes, #[source] IncreaseEarningError),
}

#[derive(Error, Debug)]
pub enum ProcessUpdateError {
    #[error("Could not consolidate rewards")]
    ConsolidateRewards(#[source] ConsolidateRewardsError),
    #[error("Could not process position update")]
    PositionUpdate(#[source] ProcessPositionUpdateError),
    #[error("Could not process tick update")]
    TickUpdate(#[source] ProcessTickUpdateError),
}

#[derive(Error, Debug)]
pub enum ProcessTickUpdateError {
    #[error("No resolved pool tick for supposedly active campaign")]
    NoPoolTick,
}

#[derive(Error, Debug)]
pub enum ProcessPositionUpdateError {
    #[error("Invalid delta {0}")]
    InvalidDelta(BigInt),
    #[error("Tried to burn from non existing position")]
    NegativeBurn,
    #[error("Tried to burn more than allowed on position")]
    BurnMoreThanAllowed,
}

#[derive(Error, Debug)]
pub enum FinalizeError {
    #[error("Could not consolidate rewards")]
    ConsolidateRewards(#[source] ConsolidateRewardsError),
}

pub struct CampaignStateUpdater {
    campaign: Campaign,
    pool: Pool,
    recoverable_rewards: Vec<RecoverableReward>,
    campaign_duration: BigUint,
    current_pool_tick: BigInt,
    earning_positions_by_id: HashMap<Bytes, EarningPosition>,
    total_active_liquidity: BigUint,
}

impl CampaignStateUpdater {
    pub fn new(
        campaign: Campaign,
        pool: Pool,
        rewards: Vec<Reward>,
        positions: Vec<Position>,
    ) -> Result<Self, NewCampaignStateUpdaterError> {
        let current_pool_tick = pool
            .tick
            .clone()
            .ok_or(NewCampaignStateUpdaterError::NoPoolTick)?;

        let campaign_duration = get_elapsed_seconds(campaign.from, campaign.to)
            .map_err(NewCampaignStateUpdaterError::GetCampaignDuration)?;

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
            pool,
            recoverable_rewards,
            campaign_duration,
            current_pool_tick,
            earning_positions_by_id,
            total_active_liquidity,
        })
    }

    fn consolidate_rewards(
        &mut self,
        timestamp: NaiveDateTime,
    ) -> Result<(), ConsolidateRewardsError> {
        let last_updated_at = self
            .campaign
            .updated_at
            .ok_or(ConsolidateRewardsError::UndefinedUpdateBlockTimestamp)?;

        let resolved_to = timestamp.min(self.campaign.to);

        let update_period_duration = get_elapsed_seconds(last_updated_at, resolved_to.clone())
            .map_err(ConsolidateRewardsError::GetLastUpdateIntervalDuration)?;

        let period_rewards_percentage =
            update_period_duration * MILLION_BIG_UINT.clone() / self.campaign_duration.clone();

        for recoverable_reward in self.recoverable_rewards.iter_mut() {
            let assignable_reward_amount = recoverable_reward.amount.clone()
                * period_rewards_percentage.clone()
                / MILLION_BIG_UINT.clone();

            if self.total_active_liquidity.is_zero() {
                recoverable_reward.increase_recoverable(assignable_reward_amount);
            } else {
                for earning_position in self.earning_positions_by_id.values_mut() {
                    if earning_position.is_active(&self.current_pool_tick) {
                        let liquidity_percentage = earning_position.liquidity.clone()
                            * MILLION_BIG_UINT.clone()
                            / self.total_active_liquidity.clone();
                        let earned_reward = assignable_reward_amount.clone()
                            * liquidity_percentage.clone()
                            / MILLION_BIG_UINT.clone();
                        earning_position
                            .increase_earning(recoverable_reward.token, earned_reward)
                            .map_err(|err| {
                                ConsolidateRewardsError::IncreaseEarning(
                                    recoverable_reward.token,
                                    earning_position.id.clone(),
                                    err,
                                )
                            })?;
                    }
                }
            }
        }

        self.campaign.updated_at = Some(resolved_to);

        Ok(())
    }

    #[tracing::instrument(skip_all, fields(campaign_id = %self.campaign.id))]
    pub fn process_update(&mut self, update: PoolUpdate) -> Result<(), ProcessUpdateError> {
        self.consolidate_rewards(update.timestamp)
            .map_err(ProcessUpdateError::ConsolidateRewards)?;

        match update.payload {
            PoolUpdatePayload::Position(position_update) => {
                self.process_position_update(position_update)
                    .map_err(ProcessUpdateError::PositionUpdate)?;
            }
            PoolUpdatePayload::Tick(tick_update) => {
                self.process_tick_update(tick_update)
                    .map_err(ProcessUpdateError::TickUpdate)?;
            }
        };

        Ok(())
    }

    #[tracing::instrument(skip_all, fields(current_pool_tick = %self.current_pool_tick, new_tick = %update.new_tick))]
    fn process_tick_update(&mut self, update: TickUpdate) -> Result<(), ProcessTickUpdateError> {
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

        Ok(())
    }

    #[tracing::instrument(skip_all)]
    fn process_position_update(
        &mut self,
        update: PositionUpdate,
    ) -> Result<(), ProcessPositionUpdateError> {
        if let Some(earning_position) = self.earning_positions_by_id.get_mut(&update.id) {
            tracing::debug!(position_id = %earning_position.id, "Updating previously registered position");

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
            let resolved_delta = update
                .delta
                .to_biguint()
                .ok_or(ProcessPositionUpdateError::NegativeBurn)?;

            tracing::debug!(position_id = %update.id, "Adding new position");

            let earning_position = EarningPosition::new(Position {
                chain_id: self.campaign.chain_id.clone(),
                campaign_id: self.campaign.id.clone(),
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

    #[tracing::instrument(skip_all, fields(timestamp = %timestamp))]
    pub fn finalize(
        mut self,
        timestamp: NaiveDateTime,
    ) -> Result<
        (
            CampaignWithPool,
            Vec<Position>,
            Vec<OngoingRewardAssignment>,
        ),
        FinalizeError,
    > {
        self.consolidate_rewards(timestamp)
            .map_err(FinalizeError::ConsolidateRewards)?;

        tracing::debug!(
            total_active_liquidity = %self.total_active_liquidity,
            "Updating entities state at block"
        );

        let mut updated_positions = vec![];
        let mut reward_assignments_by_lp =
            HashMap::<Address, HashMap<Address, OngoingRewardAssignment>>::new();

        for earning_position in self.earning_positions_by_id.into_values() {
            let (position, earnings) = earning_position.final_state();

            for (reward_token, earned) in earnings.into_iter() {
                let assignment = reward_assignments_by_lp
                    .entry(position.owner)
                    .or_insert_with(|| HashMap::new())
                    .entry(reward_token)
                    .or_insert_with(|| OngoingRewardAssignment {
                        chain_id: self.campaign.chain_id.clone(),
                        campaign_id: self.campaign.id.clone(),
                        account: position.owner,
                        token: reward_token,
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
                    .or_insert_with(|| HashMap::new())
                    .entry(reward.token)
                    .or_insert_with(|| OngoingRewardAssignment {
                        chain_id: self.campaign.chain_id.clone(),
                        campaign_id: self.campaign.id.clone(),
                        account: Address::zero(),
                        token: reward.token,
                        amount: BigUint::zero(),
                    });
                assignment.amount += recoverable;
            }
        }

        self.pool.tick = Some(self.current_pool_tick);

        Ok((
            (self.campaign, self.pool),
            updated_positions,
            reward_assignments_by_lp
                .into_values()
                .flat_map(|reward_assignment_by_lp| reward_assignment_by_lp.into_values())
                .collect::<Vec<OngoingRewardAssignment>>(),
        ))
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

        let campaign = Campaign {
            chain_id: "1".parse().unwrap(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let pool = Pool {
            campaign_chain_id: campaign.chain_id.clone(),
            campaign_id: campaign.id.clone(),
            chain_id: campaign.chain_id.clone(),
            address: Address::random(),
            amm: None,
            tick: Some("0".parse().unwrap()),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            chain_id: campaign.chain_id.clone(),
            campaign_id: campaign.id.clone(),
            token: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        let positions = vec![];

        let mut updater =
            CampaignStateUpdater::new(campaign.clone(), pool, rewards, positions).unwrap();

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
        assert_eq!(first_reward_assignment.chain_id, campaign.chain_id.clone());
        assert_eq!(first_reward_assignment.account, Address::zero());
        assert_eq!(first_reward_assignment.token, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "5000000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments.last().unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id.clone());
        assert_eq!(second_reward_assignment.chain_id, campaign.chain_id.clone());
        assert_eq!(second_reward_assignment.account, owner);
        assert_eq!(second_reward_assignment.token, reward_token.clone());
        assert_eq!(
            second_reward_assignment.amount,
            "5000000000000000000".parse().unwrap()
        );
    }

    #[test]
    fn test_success_multiple() {
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();

        let campaign = Campaign {
            chain_id: "1".parse().unwrap(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let pool = Pool {
            campaign_chain_id: campaign.chain_id.clone(),
            campaign_id: campaign.id.clone(),
            chain_id: campaign.chain_id.clone(),
            address: Address::random(),
            amm: None,
            tick: Some("0".parse().unwrap()),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            chain_id: campaign.chain_id.clone(),
            campaign_id: campaign.id.clone(),
            token: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        let positions = vec![];

        let mut updater =
            CampaignStateUpdater::new(campaign.clone(), pool, rewards, positions).unwrap();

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
        assert_eq!(first_reward_assignment.chain_id, campaign.chain_id.clone());
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments.last().unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id.clone());
        assert_eq!(second_reward_assignment.chain_id, campaign.chain_id.clone());
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token, reward_token.clone());
        assert_eq!(
            second_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );
    }

    #[test]
    fn test_success_multiple_rewards() {
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();

        let campaign = Campaign {
            chain_id: "1".parse().unwrap(),
            id: "0x01".parse().unwrap(),
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            updated_at: Some(from),
            snapshotted_at: None,
        };

        let pool = Pool {
            campaign_chain_id: campaign.chain_id.clone(),
            campaign_id: campaign.id.clone(),
            chain_id: campaign.chain_id.clone(),
            address: Address::random(),
            amm: None,
            tick: Some("0".parse().unwrap()),
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            chain_id: campaign.chain_id.clone(),
            campaign_id: campaign.id.clone(),
            token: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            chain_id: campaign.chain_id.clone(),
            campaign_id: campaign.id.clone(),
            token: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        let positions = vec![];

        let mut updater =
            CampaignStateUpdater::new(campaign.clone(), pool, rewards, positions).unwrap();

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
                a.token.cmp(&b.token)
            } else {
                by_account
            }
        });

        let first_reward_assignment = reward_assignments.get(0).unwrap();
        assert_eq!(first_reward_assignment.campaign_id, campaign.id.clone());
        assert_eq!(first_reward_assignment.chain_id, campaign.chain_id.clone());
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );
        
        let second_reward_assignment = reward_assignments.get(1).unwrap();
        assert_eq!(second_reward_assignment.campaign_id, campaign.id.clone());
        assert_eq!(second_reward_assignment.chain_id, campaign.chain_id.clone());
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token, reward_token_2);
        assert_eq!(
            second_reward_assignment.amount,
            "1500000".parse().unwrap()
        );
        
        let third_reward_assignment = reward_assignments.get(2).unwrap();
        assert_eq!(third_reward_assignment.campaign_id, campaign.id.clone());
        assert_eq!(third_reward_assignment.chain_id, campaign.chain_id.clone());
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );
        
        let fourth_reward_assignment = reward_assignments.get(3).unwrap();
        assert_eq!(fourth_reward_assignment.campaign_id, campaign.id.clone());
        assert_eq!(fourth_reward_assignment.chain_id, campaign.chain_id.clone());
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token, reward_token_2);
        assert_eq!(
            fourth_reward_assignment.amount,
            "500000".parse().unwrap()
        );
    }
}
