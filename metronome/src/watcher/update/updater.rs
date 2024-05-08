use std::collections::HashMap;

use metrom_commons::{Address, BigInt, BigUint, Bytes, Campaign, Claim, Pool, Position, Reward};
use num_traits::{CheckedSub, Signed, Zero};
use thiserror::Error;

use crate::{
    types::{BlockNumberAndTime, PoolUpdate, PositionUpdate, TickUpdate},
    utils::{get_elapsed_seconds, GetElapsedSecondsError, MILLION_BIG_UINT},
};

#[derive(Error, Debug)]
pub enum NewCampaignStateUpdaterError {
    #[error("Pool tick is not set: cannot determine the amount of currently active positions")]
    NoPoolTick,
}

#[derive(Error, Debug)]
pub enum ConsolidateRewardsError {
    #[error("Could not get campaign's update block timestamp")]
    UndefinedUpdateBlockTimestamp,
    #[error("Could not get campaign duration in seconds")]
    GetCampaignDuration(#[source] GetElapsedSecondsError),
    #[error("Could not get last update interval duration in seconds")]
    GetLastUpdateIntervalDuration(#[source] GetElapsedSecondsError),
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
    #[error("Could not consolidate rewards")]
    ConsolidateRewards(#[source] ConsolidateRewardsError),
    #[error("No resolved pool tick for supposedly active campaign")]
    NoPoolTick,
}

#[derive(Error, Debug)]
pub enum ProcessPositionUpdateError {
    #[error("Could not consolidate rewards")]
    ConsolidateRewards(#[source] ConsolidateRewardsError),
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

struct PositionEarning {
    consolidated_per_liquidity: BigUint,
    earned: BigUint,
}

struct PositionWithEarnings {
    position: Position,
    earning_by_reward: HashMap<Address, PositionEarning>,
}

struct RewardWithAccounting {
    reward: Reward,
    per_liquidity: BigUint,
    recoverable: BigUint,
}

pub struct CampaignStateUpdater {
    campaign: Campaign,
    pool: Pool,
    rewards_with_accounting: Vec<RewardWithAccounting>,

    // this field spares us from unwrapping the optional "tick"
    // field on the pool model each time we need it
    current_pool_tick: BigInt,

    position_with_earnings_by_id: HashMap<Bytes, PositionWithEarnings>,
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

        let mut total_active_liquidity = BigUint::zero();
        let mut position_with_earnings_by_id = HashMap::new();
        for position in positions.into_iter() {
            if position.is_active(&current_pool_tick) {
                total_active_liquidity += position.liquidity.clone();
            }

            position_with_earnings_by_id.insert(
                position.id.clone(),
                PositionWithEarnings {
                    position,
                    earning_by_reward: HashMap::new(),
                },
            );
        }

        let mut rewards_with_accounting = Vec::with_capacity(rewards.len());
        for reward in rewards.into_iter() {
            rewards_with_accounting.push(RewardWithAccounting {
                reward,
                recoverable: BigUint::zero(),
                per_liquidity: BigUint::zero(),
            });
        }

        Ok(Self {
            campaign,
            pool,
            rewards_with_accounting,
            current_pool_tick,
            position_with_earnings_by_id,
            total_active_liquidity,
        })
    }

    fn consolidate_rewards(
        campaign: &mut Campaign,
        update_block: &BlockNumberAndTime,
        rewards_with_accounting: &mut Vec<RewardWithAccounting>,
        total_active_liquidity: &BigUint,
        updated_position: &mut PositionWithEarnings,
    ) -> Result<(), ConsolidateRewardsError> {
        let last_update_timestamp = campaign
            .update_block_timestamp
            .ok_or(ConsolidateRewardsError::UndefinedUpdateBlockTimestamp)?;

        let resolved_last_update_time = last_update_timestamp.min(campaign.to);
        let resolved_update_time = update_block.time.min(campaign.to);

        let campaign_duration = get_elapsed_seconds(campaign.from, campaign.to)
            .map_err(ConsolidateRewardsError::GetCampaignDuration)?;

        let update_period_seconds =
            get_elapsed_seconds(resolved_last_update_time, resolved_update_time)
                .map_err(ConsolidateRewardsError::GetLastUpdateIntervalDuration)?;

        let assignable_rewards_percentage =
            update_period_seconds.clone() * MILLION_BIG_UINT.clone() / campaign_duration.clone();

        for reward_with_accounting in rewards_with_accounting.iter_mut() {
            let assignable_reward_amount = reward_with_accounting.reward.amount.clone()
                * assignable_rewards_percentage.clone()
                / MILLION_BIG_UINT.clone();

            if total_active_liquidity.is_zero() {
                // set rewards as unassignable
                reward_with_accounting.recoverable += assignable_reward_amount
            } else {
                reward_with_accounting.per_liquidity +=
                    assignable_reward_amount / total_active_liquidity.clone();
            }

            let earning_by_reward = updated_position
                .earning_by_reward
                .entry(reward_with_accounting.reward.token)
                .or_insert_with(|| PositionEarning {
                    earned: BigUint::zero(),
                    consolidated_per_liquidity: BigUint::zero(),
                });

            earning_by_reward.earned += updated_position.position.liquidity.clone()
                * (reward_with_accounting.per_liquidity.clone()
                    - earning_by_reward.consolidated_per_liquidity.clone());
            earning_by_reward.consolidated_per_liquidity =
                reward_with_accounting.per_liquidity.clone();
        }

        campaign.update_block_number = Some(update_block.number.clone());
        campaign.update_block_timestamp = Some(update_block.time);

        Ok(())
    }

    #[tracing::instrument(skip_all, fields(campaign_id = %self.campaign.id))]
    pub fn process_update(&mut self, update: PoolUpdate) -> Result<(), ProcessUpdateError> {
        match update {
            PoolUpdate::Position(position_update) => {
                self.process_position_update(position_update)
                    .map_err(ProcessUpdateError::PositionUpdate)?;
            }
            PoolUpdate::Tick(tick_update) => {
                self.process_tick_update(tick_update)
                    .map_err(ProcessUpdateError::TickUpdate)?;
            }
        };

        Ok(())
    }

    #[tracing::instrument(
        skip_all,
        fields(
            campaign_id = %self.campaign.id,
            update_block = %update.block.number,
            current_pool_tick = %self.current_pool_tick,
            new_tick = %update.new_tick
        )
    )]
    fn process_tick_update(&mut self, update: TickUpdate) -> Result<(), ProcessTickUpdateError> {
        for position_with_earnings in self.position_with_earnings_by_id.values_mut() {
            let active_pre_update = position_with_earnings
                .position
                .is_active(&self.current_pool_tick);
            let active_post_update = position_with_earnings.position.is_active(&update.new_tick);

            if active_pre_update && !active_post_update {
                Self::consolidate_rewards(
                    &mut self.campaign,
                    &update.block,
                    &mut self.rewards_with_accounting,
                    &self.total_active_liquidity,
                    position_with_earnings,
                )
                .map_err(ProcessTickUpdateError::ConsolidateRewards)?;
                self.total_active_liquidity -= position_with_earnings.position.liquidity.clone();
            } else if !active_pre_update && active_post_update {
                Self::consolidate_rewards(
                    &mut self.campaign,
                    &update.block,
                    &mut self.rewards_with_accounting,
                    &self.total_active_liquidity,
                    position_with_earnings,
                )
                .map_err(ProcessTickUpdateError::ConsolidateRewards)?;
                self.total_active_liquidity += position_with_earnings.position.liquidity.clone();
            }
        }

        self.current_pool_tick = update.new_tick;

        Ok(())
    }

    #[tracing::instrument(
        skip_all,
        fields(campaign_id = %self.campaign.id, update_block = %update.block.number)
    )]
    fn process_position_update(
        &mut self,
        update: PositionUpdate,
    ) -> Result<(), ProcessPositionUpdateError> {
        if let Some(updated_position_with_earnings) =
            self.position_with_earnings_by_id.get_mut(&update.id)
        {
            tracing::debug!(position_id = %updated_position_with_earnings.position.id, "Updating previously registered position");

            Self::consolidate_rewards(
                &mut self.campaign,
                &update.block,
                &mut self.rewards_with_accounting,
                &self.total_active_liquidity,
                updated_position_with_earnings,
            )
            .map_err(ProcessPositionUpdateError::ConsolidateRewards)?;

            let absolute_delta = BigUint(update.delta.abs().to_biguint().ok_or(
                ProcessPositionUpdateError::InvalidDelta(update.delta.clone()),
            )?);
            if update.delta.is_negative() {
                updated_position_with_earnings.position.liquidity = BigUint(
                    updated_position_with_earnings
                        .position
                        .liquidity
                        .checked_sub(&absolute_delta)
                        .ok_or(ProcessPositionUpdateError::BurnMoreThanAllowed)?,
                );
            } else {
                updated_position_with_earnings.position.liquidity += absolute_delta.clone();
            }

            if updated_position_with_earnings
                .position
                .is_active(&self.current_pool_tick)
            {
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

            let added_position = Position {
                chain_id: self.campaign.chain_id.clone(),
                campaign_id: self.campaign.id.clone(),
                id: update.id.clone(),
                owner: update.owner,
                lower_tick: update.lower_tick,
                upper_tick: update.upper_tick,
                liquidity: resolved_delta.clone(),
                direct: update.direct,
                update_block: update.block.number.clone(),
            };
            let mut added_position_with_earnings = PositionWithEarnings {
                position: added_position,
                earning_by_reward: HashMap::new(),
            };

            if added_position_with_earnings
                .position
                .is_active(&self.current_pool_tick)
            {
                Self::consolidate_rewards(
                    &mut self.campaign,
                    &update.block,
                    &mut self.rewards_with_accounting,
                    &self.total_active_liquidity,
                    &mut added_position_with_earnings,
                )
                .map_err(ProcessPositionUpdateError::ConsolidateRewards)?;
                self.total_active_liquidity += resolved_delta;
            }

            self.position_with_earnings_by_id
                .insert(update.id, added_position_with_earnings);
        }

        Ok(())
    }

    #[tracing::instrument(
        skip_all,
        fields(campaign_id = %self.campaign.id, update_block = %block.number)
    )]
    pub fn finalize(
        mut self,
        block: BlockNumberAndTime,
    ) -> Result<(Campaign, Pool, Vec<Reward>, Vec<Position>, Vec<Claim>), FinalizeError> {
        tracing::debug!(
            total_active_liquidity = %self.total_active_liquidity,
            "Updating entities state at block"
        );

        let mut updated_positions = vec![];
        let mut update_period_claims_by_lp = HashMap::<Address, Claim>::new();
        for mut position_with_earnings in self.position_with_earnings_by_id.into_values() {
            Self::consolidate_rewards(
                &mut self.campaign,
                &block,
                &mut self.rewards_with_accounting,
                &self.total_active_liquidity,
                &mut position_with_earnings,
            )
            .map_err(FinalizeError::ConsolidateRewards)?;

            for (reward_token, position_earning) in
                position_with_earnings.earning_by_reward.iter_mut()
            {
                if position_earning.earned.is_zero() {
                    continue;
                }

                let claim = update_period_claims_by_lp
                    .entry(position_with_earnings.position.owner)
                    .or_insert_with(|| Claim {
                        chain_id: self.campaign.chain_id.clone(),
                        campaign_id: self.campaign.id.clone(),
                        account: position_with_earnings.position.owner,
                        token: *reward_token,
                        amount: BigUint::zero(),
                    });
                claim.amount += position_earning.earned.clone();
            }

            updated_positions.push(position_with_earnings.position);
        }

        let mut rewards = vec![];
        for reward_with_accounting in self.rewards_with_accounting.into_iter() {
            if !reward_with_accounting.recoverable.is_zero() {
                let claim = update_period_claims_by_lp
                    .entry(Address::zero())
                    .or_insert_with(|| Claim {
                        chain_id: self.campaign.chain_id.clone(),
                        campaign_id: self.campaign.id.clone(),
                        account: Address::zero(),
                        token: reward_with_accounting.reward.token,
                        amount: BigUint::zero(),
                    });
                claim.amount += reward_with_accounting.recoverable;
            }

            rewards.push(reward_with_accounting.reward);
        }

        self.pool.tick = Some(self.current_pool_tick);

        Ok((
            self.campaign,
            self.pool,
            rewards,
            updated_positions,
            update_period_claims_by_lp.into_values().collect(),
        ))
    }
}
