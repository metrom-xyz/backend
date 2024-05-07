use std::collections::HashMap;

use chrono::NaiveDateTime;
use metrom_commons::{
    BigInt, BigUint, Bytes, Campaign, Pool, Position, Reward, UpdatePositionWeightError,
};
use num_traits::{CheckedSub, Signed};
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
pub enum UpdateRecoverableRewardsError {
    #[error("Could not get campaign's update block timestamp")]
    UndefinedUpdateBlockTimestamp,
    #[error("Could not get campaign duration in seconds")]
    GetCampaignDuration(#[source] GetElapsedSecondsError),
    #[error("Could not get last update interval duration in seconds")]
    GetLastUpdateIntervalDuration(#[source] GetElapsedSecondsError),
}

#[derive(Error, Debug)]
pub enum ProcessUpdateError {
    #[error("Could not update recoverable rewards")]
    UpdateRecoverableRewards(#[source] UpdateRecoverableRewardsError),
    #[error("Could not process position update")]
    PositionUpdate(#[source] ProcessPositionUpdateError),
    #[error("Could not process tick update")]
    TickUpdate(#[source] ProcessTickUpdateError),
}

#[derive(Error, Debug)]
pub enum ProcessTickUpdateError {
    #[error("No resolved pool tick for supposedly active campaign")]
    NoPoolTick,
    #[error("Could not update position weight")]
    UpdatePositionWeight(#[source] UpdatePositionWeightError),
}

#[derive(Error, Debug)]
pub enum ProcessPositionUpdateError {
    #[error("No resolved pool tick for supposedly active campaign")]
    NoPoolTick,
    #[error("Invalid delta {0}")]
    InvalidDelta(BigInt),
    #[error("Negative update block range")]
    NegativeUpdateBlocksRange,
    #[error("Tried to burn from non existing position")]
    NegativeBurn,
    #[error("Tried to burn more than allowed on position")]
    BurnMoreThanAllowed,
    #[error("Could not update position weight")]
    UpdateWeight(#[source] UpdatePositionWeightError),
}

#[derive(Error, Debug)]
pub enum GetUpdatedEntitiesAtBlock {
    #[error("Could not update recoverable rewards")]
    UpdateRecoverableRewards(#[source] UpdateRecoverableRewardsError),
    #[error("Could not update weight")]
    UpdateWeight(#[source] UpdatePositionWeightError),
}

pub struct CampaignStateUpdater {
    campaign: Campaign,
    pool: Pool,
    rewards: Vec<Reward>,

    // this field helps avoiding us to unwrap the optional "tick"
    // field on the pool model
    current_pool_tick: BigInt,

    positions_by_id: HashMap<Bytes, Position>,
    active_positions_amount: usize,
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

        let mut active_positions_amount = 0;
        let positions_by_id = positions
            .into_iter()
            .fold(HashMap::new(), |mut map, position| {
                if position.is_active(&current_pool_tick) {
                    active_positions_amount += 1;
                }

                map.insert(position.id.clone(), position);
                map
            });

        Ok(Self {
            campaign,
            pool,
            rewards,
            current_pool_tick,
            positions_by_id,
            active_positions_amount,
        })
    }

    fn update_recoverable_rewards(
        &mut self,
        update_time: NaiveDateTime,
    ) -> Result<(), UpdateRecoverableRewardsError> {
        if self.active_positions_amount > 0 {
            return Ok(());
        }

        let campaign_update_block_timestamp = self
            .campaign
            .update_block_timestamp
            .ok_or(UpdateRecoverableRewardsError::UndefinedUpdateBlockTimestamp)?;
        let resolved_update_time = update_time.min(self.campaign.to);
        let campaign_duration = get_elapsed_seconds(self.campaign.from, self.campaign.to)
            .map_err(UpdateRecoverableRewardsError::GetCampaignDuration)?;
        let last_update_interval_duration =
            get_elapsed_seconds(campaign_update_block_timestamp, resolved_update_time)
                .map_err(UpdateRecoverableRewardsError::GetLastUpdateIntervalDuration)?;
        let recoverable_percentage = last_update_interval_duration.clone()
            * MILLION_BIG_UINT.clone()
            / campaign_duration.clone();

        // set rewards as unassignable
        for reward in self.rewards.iter_mut() {
            reward.recoverable +=
                reward.amount.clone() * recoverable_percentage.clone() / MILLION_BIG_UINT.clone()
        }

        Ok(())
    }

    #[tracing::instrument(skip_all, fields(campaign_id = %self.campaign.id))]
    pub fn process_update(&mut self, update: PoolUpdate) -> Result<(), ProcessUpdateError> {
        let update_block = update.block();
        self.update_recoverable_rewards(update_block.time.clone())
            .map_err(ProcessUpdateError::UpdateRecoverableRewards)?;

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

        self.campaign.update_block_number = Some(update_block.number);
        self.campaign.update_block_timestamp = Some(update_block.time);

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
        let mut new_tick_in_range_positions = 0;
        for position in self.positions_by_id.values_mut() {
            if position.is_active(&self.current_pool_tick) {
                position
                    .update_weight(&update.block.number)
                    .map_err(ProcessTickUpdateError::UpdatePositionWeight)?;
            }

            if position.is_active(&update.new_tick) {
                new_tick_in_range_positions += 1;
            }
        }

        self.current_pool_tick = update.new_tick;
        self.active_positions_amount = new_tick_in_range_positions;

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
        if let Some(updated_position) = self.positions_by_id.get_mut(&update.id) {
            tracing::debug!(position_id = %updated_position.id, "Updating previously registered position");

            let active_pre_update = updated_position.is_active(&self.current_pool_tick);

            if active_pre_update {
                tracing::debug!(
                    position_id = %updated_position.id,
                    position_lower_tick = %updated_position.lower_tick,
                    position_lower_tick = %updated_position.upper_tick,
                    "Updating position weight as it currently is in range"
                );
                updated_position
                    .update_weight(&update.block.number)
                    .map_err(ProcessPositionUpdateError::UpdateWeight)?;
            }

            let absolute_delta = BigUint(update.delta.abs().to_biguint().ok_or(
                ProcessPositionUpdateError::InvalidDelta(update.delta.clone()),
            )?);
            if update.delta.is_negative() {
                updated_position.liquidity = BigUint(
                    updated_position
                        .liquidity
                        .checked_sub(&absolute_delta)
                        .ok_or(ProcessPositionUpdateError::BurnMoreThanAllowed)?,
                );
            } else {
                updated_position.liquidity += absolute_delta;
            }

            let active_post_update = updated_position.is_active(&self.current_pool_tick);

            if !active_pre_update && active_post_update {
                self.active_positions_amount += 1;
            } else if active_pre_update && !active_post_update {
                self.active_positions_amount -= 1;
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
                liquidity: resolved_delta,
                direct: update.direct,
                weight: BigUint::zero(),
                update_block: update.block.number,
            };

            if added_position.is_active(&self.current_pool_tick) {
                self.active_positions_amount += 1;
            }

            self.positions_by_id.insert(update.id, added_position);
        }

        Ok(())
    }

    #[tracing::instrument(
        skip_all,
        fields(campaign_id = %self.campaign.id, update_block = %block.number)
    )]
    pub fn get_updated_entities_at_block(
        mut self,
        block: BlockNumberAndTime,
    ) -> Result<(Campaign, Pool, Vec<Reward>, Vec<Position>), GetUpdatedEntitiesAtBlock> {
        tracing::debug!(
            active_positions_amount = self.active_positions_amount,
            "Updating entities state at block"
        );

        self.update_recoverable_rewards(block.time)
            .map_err(GetUpdatedEntitiesAtBlock::UpdateRecoverableRewards)?;

        if self.active_positions_amount > 0 {
            for position in self.positions_by_id.values_mut() {
                if position.is_active(&self.current_pool_tick) {
                    position
                        .update_weight(&block.number)
                        .map_err(GetUpdatedEntitiesAtBlock::UpdateWeight)?;
                }
            }
        }

        self.campaign.update_block_number = Some(block.number);
        self.campaign.update_block_timestamp = Some(block.time);
        self.pool.tick = Some(self.current_pool_tick);

        Ok((
            self.campaign,
            self.pool,
            self.rewards,
            self.positions_by_id
                .into_values()
                .collect::<Vec<Position>>(),
        ))
    }
}
