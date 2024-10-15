use std::{collections::HashMap, sync::Arc};

use alloy::primitives::{Address, BigIntConversionError, Bytes, I256, U256};
use chrono::{NaiveDateTime, TimeDelta};
use metrom_commons::types::{
    merkle_tree::RewardAssignment,
    specification::{KpiGoal, KpiSpecification},
};
use metrom_resolver_client::{ResolveError, ResolverClient};
use ruint::uint;
use thiserror::Error;

use crate::{
    db::campaigns::{Position, ProcessableCampaign, Reward},
    types::misc::{PoolUpdate, PoolUpdatePayload, PositionUpdate, TickUpdate},
};

static ONE_MILLION: U256 = uint!(1_000_000_U256);

#[derive(Error, Debug)]
pub enum NewCampaignUpdatesProcessorError {
    #[error("Pool tick is not set: cannot determine the amount of currently active positions")]
    NoPoolTick,
    #[error("Could not process the campaign's update period")]
    ProcessPeriod(#[source] ProcessPeriodError),
    #[error("Could not process the campaign's KPI specification")]
    ProcessKpi(#[source] ResolveError),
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
    InvalidDelta(I256, #[source] BigIntConversionError),
    #[error("Tried to burn from non existing position")]
    NegativeBurn(#[source] BigIntConversionError),
    #[error("Tried to burn more than allowed on position")]
    BurnMoreThanAllowed,
}

struct DistributableReward {
    pub token: Address,
    pub initial_amount: U256,
    pub recoverable: U256,
    pub distributed: HashMap<Address, U256>,
}

fn process_positions(
    positions: Vec<Position>,
    current_tick: I256,
) -> (U256, HashMap<Bytes, Position>) {
    let mut total_active_liquidity = U256::ZERO;
    let mut positions_by_id = HashMap::new();
    for position in positions.into_iter() {
        if position.is_active(current_tick) {
            total_active_liquidity += &position.liquidity;
        }

        positions_by_id.insert(position.id.clone(), position);
    }
    (total_active_liquidity, positions_by_id)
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

pub struct CampaignUpdatesProcessor {
    updating_to: NaiveDateTime,
    update_period_duration: U256,
    campaign: ProcessableCampaign,
    rewards: Vec<DistributableReward>,
    current_pool_tick: I256,
    positions_by_id: HashMap<Bytes, Position>,
    total_active_liquidity: U256,
}

impl CampaignUpdatesProcessor {
    pub async fn new(
        chain_id: i32,
        resolver: Arc<ResolverClient>,
        campaign: ProcessableCampaign,
        rewards: Vec<Reward>,
        positions: Vec<Position>,
        updating_to: NaiveDateTime,
    ) -> Result<Self, NewCampaignUpdatesProcessorError> {
        let current_pool_tick = campaign
            .tick
            .clone()
            .ok_or(NewCampaignUpdatesProcessorError::NoPoolTick)?;

        let (total_active_liquidity, positions_by_id) =
            process_positions(positions, current_pool_tick);

        let (updating_to, update_period_duration, period_rewards_percentage) =
            process_period(&campaign, updating_to)
                .map_err(NewCampaignUpdatesProcessorError::ProcessPeriod)?;

        let distributable_rewards_percentage = if let Some(kpi_specification) = campaign
            .specification
            .as_ref()
            .and_then(|specification| specification.kpi.as_ref())
        {
            process_kpi(
                resolver.clone(),
                chain_id,
                campaign.pool_address,
                kpi_specification,
            )
            .await
            .map_err(NewCampaignUpdatesProcessorError::ProcessKpi)?
        } else {
            1.0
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

        Ok(Self {
            updating_to,
            campaign,
            update_period_duration: f64_to_u256(update_period_duration),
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

        for reward in self.rewards.iter_mut() {
            let assignable_reward_amount =
                reward.initial_amount * period_rewards_percentage / ONE_MILLION;

            if self.total_active_liquidity.is_zero() {
                reward.recoverable += assignable_reward_amount;
            } else {
                for position in self.positions_by_id.values_mut() {
                    if position.is_active(self.current_pool_tick) {
                        let liquidity_percentage =
                            position.liquidity * ONE_MILLION / self.total_active_liquidity;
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
            let active_pre_update = position.is_active(self.current_pool_tick);
            let active_post_update = position.is_active(update.new_tick);

            if active_pre_update && !active_post_update {
                self.total_active_liquidity -= position.liquidity;
            } else if !active_pre_update && active_post_update {
                self.total_active_liquidity += position.liquidity;
            }
        }

        self.current_pool_tick = update.new_tick;
    }

    fn process_position_update(
        &mut self,
        update: PositionUpdate,
    ) -> Result<(), ProcessPositionUpdateError> {
        if let Some(position) = self.positions_by_id.get_mut(&update.id) {
            let absolute_delta: U256 = update
                .delta
                .abs()
                .try_into()
                .map_err(|err| ProcessPositionUpdateError::InvalidDelta(update.delta, err))?;
            if update.delta.is_negative() {
                position.liquidity = position
                    .liquidity
                    .checked_sub(absolute_delta)
                    .ok_or(ProcessPositionUpdateError::BurnMoreThanAllowed)?;
            } else {
                position.liquidity += absolute_delta;
            }

            if position.is_active(self.current_pool_tick) {
                if update.delta.is_negative() {
                    self.total_active_liquidity -= absolute_delta;
                } else {
                    self.total_active_liquidity += absolute_delta;
                }
            }
        } else {
            let resolved_delta: U256 = update
                .delta
                .try_into()
                .map_err(ProcessPositionUpdateError::NegativeBurn)?;

            let position = Position {
                id: update.id.clone(),
                owner: update.owner,
                lower_tick: update.lower_tick,
                upper_tick: update.upper_tick,
                liquidity: resolved_delta,
                direct: update.direct,
            };

            if position.is_active(self.current_pool_tick) {
                self.total_active_liquidity += resolved_delta;
            }

            self.positions_by_id.insert(update.id, position);
        }

        Ok(())
    }

    pub fn finalize(
        mut self,
    ) -> Result<
        (ProcessableCampaign, Vec<Position>, Vec<RewardAssignment>),
        PeriodRewardPercentageError,
    > {
        self.consolidate_rewards(self.updating_to)?;

        let mut reward_assignments = HashMap::<Address, HashMap<Address, RewardAssignment>>::new();

        for reward in self.rewards.into_iter() {
            if !reward.recoverable.is_zero() {
                let assignment = reward_assignments
                    .entry(Address::ZERO)
                    .or_default()
                    .entry(reward.token)
                    .or_insert_with(|| RewardAssignment {
                        account: Address::ZERO,
                        token_address: reward.token,
                        amount: U256::ZERO,
                    });
                assignment.amount += reward.recoverable;
            }

            for (account, earned) in reward.distributed.into_iter() {
                if !earned.is_zero() {
                    let assignment = reward_assignments
                        .entry(account)
                        .or_default()
                        .entry(reward.token)
                        .or_insert_with(|| RewardAssignment {
                            account,
                            token_address: reward.token,
                            amount: U256::ZERO,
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
                .collect::<Vec<RewardAssignment>>(),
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
    use std::{cmp::Ordering, time::Duration};

    use alloy::primitives::B256;
    use chrono::DateTime;
    use metrom_commons::types::specification::Specification;
    use wiremock::{
        matchers::{body_partial_json, method, path},
        Mock, MockServer, ResponseTemplate,
    };

    use super::*;

    async fn mock_tvl_response(
        mock_server: &MockServer,
        chain_id: i32,
        pool_address: Address,
        tvl: Option<f64>,
    ) {
        let mut body = HashMap::new();
        body.insert(chain_id.to_string(), vec![pool_address]);

        let mut response = HashMap::new();
        if let Some(tvl) = tvl {
            let mut pool_tvl = HashMap::new();
            pool_tvl.insert(pool_address, tvl);
            response.insert(chain_id, pool_tvl);
        } else {
            response.insert(chain_id, HashMap::new());
        }

        Mock::given(method("POST"))
            .and(path("/v1/resolvers/tvls"))
            .and(body_partial_json(body))
            .respond_with(ResponseTemplate::new(200).set_body_json(response))
            .up_to_n_times(1)
            .mount(mock_server)
            .await;
    }

    #[tokio::test]
    async fn test_success_no_liquidity() {
        let resolver =
            Arc::new(ResolverClient::new("mocked".into(), Duration::from_secs(0)).unwrap());
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
            updated_at: Some(from),
            specification: None,
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
            campaign.clone(),
            rewards,
            positions,
            to,
        )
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
                    id: Bytes::new(),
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
    async fn test_success_multiple() {
        let resolver =
            Arc::new(ResolverClient::new("mocked".into(), Duration::from_secs(0)).unwrap());
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
            updated_at: Some(from),
            specification: None,
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: Bytes::new(),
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
    async fn test_success_multiple_rewards() {
        let resolver =
            Arc::new(ResolverClient::new("mocked".into(), Duration::from_secs(0)).unwrap());
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
            updated_at: Some(from),
            specification: None,
        };

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: Bytes::new(),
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
        let mock_server = MockServer::start().await;
        let resolver =
            Arc::new(ResolverClient::new(mock_server.uri(), Duration::from_secs(5)).unwrap());
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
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

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        mock_tvl_response(&mock_server, chain_id, pool_address, None).await;

        let positions = vec![];

        assert!(CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
            campaign.clone(),
            rewards,
            positions,
            to,
        )
        .await
        .is_err_and(|err| matches!(err, NewCampaignUpdatesProcessorError::ProcessKpi(_))));
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements() {
        let mock_server = MockServer::start().await;
        let resolver =
            Arc::new(ResolverClient::new(mock_server.uri(), Duration::from_secs(5)).unwrap());
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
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

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        mock_tvl_response(&mock_server, chain_id, pool_address, Some(50.0)).await;

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: Bytes::new(),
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
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements() {
        let mock_server = MockServer::start().await;
        let resolver =
            Arc::new(ResolverClient::new(mock_server.uri(), Duration::from_secs(5)).unwrap());
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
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

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        mock_tvl_response(&mock_server, chain_id, pool_address, None).await;

        let positions = vec![];

        assert!(CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
            campaign.clone(),
            rewards,
            positions,
            to,
        )
        .await
        .is_err_and(|err| matches!(err, NewCampaignUpdatesProcessorError::ProcessKpi(_))));
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements() {
        let mock_server = MockServer::start().await;
        let resolver =
            Arc::new(ResolverClient::new(mock_server.uri(), Duration::from_secs(5)).unwrap());

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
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

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        mock_tvl_response(&mock_server, chain_id, pool_address, Some(50.0)).await;

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: Bytes::new(),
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
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound(
    ) {
        let mock_server = MockServer::start().await;
        let resolver =
            Arc::new(ResolverClient::new(mock_server.uri(), Duration::from_secs(5)).unwrap());

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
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

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        mock_tvl_response(&mock_server, chain_id, pool_address, Some(50.0)).await;

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: Bytes::new(),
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
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound(
    ) {
        let mock_server = MockServer::start().await;
        let resolver =
            Arc::new(ResolverClient::new(mock_server.uri(), Duration::from_secs(5)).unwrap());

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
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

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        mock_tvl_response(&mock_server, chain_id, pool_address, Some(100.0)).await;

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: Bytes::new(),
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
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound(
    ) {
        let mock_server = MockServer::start().await;
        let resolver =
            Arc::new(ResolverClient::new(mock_server.uri(), Duration::from_secs(5)).unwrap());

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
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

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        mock_tvl_response(&mock_server, chain_id, pool_address, Some(200.0)).await;

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: Bytes::new(),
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
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound(
    ) {
        let mock_server = MockServer::start().await;
        let resolver =
            Arc::new(ResolverClient::new(mock_server.uri(), Duration::from_secs(5)).unwrap());

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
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

        let mut rewards: Vec<Reward> = vec![];

        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward);

        mock_tvl_response(&mock_server, chain_id, pool_address, Some(250.0)).await;

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: Bytes::new(),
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
        let mock_server = MockServer::start().await;
        let resolver =
            Arc::new(ResolverClient::new(mock_server.uri(), Duration::from_secs(5)).unwrap());

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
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

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        mock_tvl_response(&mock_server, chain_id, pool_address, None).await;

        let positions = vec![];

        assert!(CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
            campaign.clone(),
            rewards,
            positions,
            to,
        )
        .await
        .is_err_and(|err| matches!(err, NewCampaignUpdatesProcessorError::ProcessKpi(_))));
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_multiple_rewards(
    ) {
        let mock_server = MockServer::start().await;
        let resolver =
            Arc::new(ResolverClient::new(mock_server.uri(), Duration::from_secs(5)).unwrap());

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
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

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        mock_tvl_response(&mock_server, chain_id, pool_address, Some(50.0)).await;

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: Bytes::new(),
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
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements_multiple_rewards(
    ) {
        let mock_server = MockServer::start().await;
        let resolver =
            Arc::new(ResolverClient::new(mock_server.uri(), Duration::from_secs(5)).unwrap());

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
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

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        mock_tvl_response(&mock_server, chain_id, pool_address, None).await;

        let positions = vec![];

        assert!(CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
            campaign.clone(),
            rewards,
            positions,
            to,
        )
        .await
        .is_err_and(|err| matches!(err, NewCampaignUpdatesProcessorError::ProcessKpi(_))));
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements_multiple_review(
    ) {
        let mock_server = MockServer::start().await;
        let resolver =
            Arc::new(ResolverClient::new(mock_server.uri(), Duration::from_secs(5)).unwrap());

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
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

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        mock_tvl_response(&mock_server, chain_id, pool_address, Some(50.0)).await;

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: Bytes::new(),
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
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound_multiple_rewards(
    ) {
        let mock_server = MockServer::start().await;
        let resolver =
            Arc::new(ResolverClient::new(mock_server.uri(), Duration::from_secs(5)).unwrap());

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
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

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        mock_tvl_response(&mock_server, chain_id, pool_address, Some(50.0)).await;

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: Bytes::new(),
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
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound_multiple_rewards(
    ) {
        let mock_server = MockServer::start().await;
        let resolver =
            Arc::new(ResolverClient::new(mock_server.uri(), Duration::from_secs(5)).unwrap());

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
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

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        mock_tvl_response(&mock_server, chain_id, pool_address, Some(100.0)).await;

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: Bytes::new(),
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
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound_multiple_rewards(
    ) {
        let mock_server = MockServer::start().await;
        let resolver =
            Arc::new(ResolverClient::new(mock_server.uri(), Duration::from_secs(5)).unwrap());

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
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

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        mock_tvl_response(&mock_server, chain_id, pool_address, Some(200.0)).await;

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: Bytes::new(),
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound_multiple_rewards(
    ) {
        let mock_server = MockServer::start().await;
        let resolver =
            Arc::new(ResolverClient::new(mock_server.uri(), Duration::from_secs(5)).unwrap());

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
            amm: "amm".into(),
            pool_address,
            tick: Some("0".parse().unwrap()),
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

        let mut rewards: Vec<Reward> = vec![];

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: "10000000000000000000".parse().unwrap(), // 1 ether
        };
        rewards.push(reward_1);

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: "2000000".parse().unwrap(), // 2 units of token with 6 decimals
        };
        rewards.push(reward_2);

        mock_tvl_response(&mock_server, chain_id, pool_address, Some(250.0)).await;

        let positions = vec![];

        let mut updater = CampaignUpdatesProcessor::new(
            chain_id,
            resolver,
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
                payload: PoolUpdatePayload::Position(PositionUpdate {
                    id: Bytes::new(),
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
}
