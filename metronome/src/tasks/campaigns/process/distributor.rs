use std::{
    collections::{hash_map::Entry, HashMap},
    fmt::Display,
    hash::Hash,
    sync::Arc,
};

use alloy::primitives::{address, Address, B256, U256};
use chrono::{NaiveDateTime, TimeDelta};
use metrom_commons::types::{
    merkle_tree::RewardAssignment,
    specification::{KpiGoal, Specification},
};
use ruint::uint;
use thiserror::Error;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;
use crate::db::{
    campaigns::{
        KpiMeasurement, PointAssignment, Position, ProcessableCampaign,
        ProcessableCampaignDistributables, UpdatedDistributions,
    },
    ReadDbError,
};

pub static ONE_MILLION: U256 = uint!(1_000_000_U256);
static DEFAULT_BLACKLISTED_ADDRESSES: [Address; 2] = [
    address!("0000000000000000000000000000000000000000"),
    address!("000000000000000000000000000000000000dead"),
];

pub trait DistributablePosition: Into<Position> {
    type Id: Hash + Eq + Display;

    fn id(&self) -> Self::Id;

    fn owner(&self) -> Address;

    fn active_liquidity(
        &self,
        campaign: &ProcessableCampaign,
    ) -> Result<U256, Box<dyn std::error::Error + Send + Sync>>;
}

struct ActivePosition {
    pub owner: Address,
    pub liquidity: U256,
}

pub struct FinalizedDistributionsBundle {
    pub campaign: ProcessableCampaign,
    pub positions: Vec<Position>,
    pub distributions: UpdatedDistributions,
    pub kpi_measurement: Option<KpiMeasurement>,
}

struct DistributableReward {
    token_address: Address,
    amount: U256,
    distributed: HashMap<Address, U256>,
}

struct DistributablePoints {
    amount: U256,
    distributed: HashMap<Address, U256>,
}

enum Distributables {
    Rewards(Vec<DistributableReward>),
    Points(DistributablePoints),
}

impl Distributables {
    pub fn distribute(
        &mut self,
        to: Address,
        period_percentage: U256,
        position_active_liquidity: U256,
        total_active_liquidity: U256,
    ) {
        match self {
            Distributables::Points(points) => {
                *points.distributed.entry(to).or_default() +=
                    points.amount * period_percentage * position_active_liquidity
                        / ONE_MILLION
                        / total_active_liquidity;
            }
            Distributables::Rewards(rewards) => {
                for reward in rewards.iter_mut() {
                    *reward.distributed.entry(to).or_default() +=
                        reward.amount * period_percentage * position_active_liquidity
                            / ONE_MILLION
                            / total_active_liquidity;
                }
            }
        }
    }

    pub fn mark_for_recovery(&mut self, period_percentage: U256) {
        match self {
            Distributables::Points(_) => {
                // points cannot be recovered
            }
            Distributables::Rewards(rewards) => {
                for reward in rewards.iter_mut() {
                    *reward.distributed.entry(Address::ZERO).or_default() +=
                        reward.amount * period_percentage / ONE_MILLION;
                }
            }
        }
    }

    pub fn finalize(self) -> UpdatedDistributions {
        match self {
            Distributables::Points(points) => {
                let assignments = points
                    .distributed
                    .into_iter()
                    .map(|(account, earned)| PointAssignment {
                        account,
                        amount: earned,
                    })
                    .collect();

                UpdatedDistributions::Points(assignments)
            }
            Distributables::Rewards(rewards) => {
                let mut assignments = vec![];

                for reward in rewards.into_iter() {
                    for (account, earned) in reward.distributed.into_iter() {
                        if earned.is_zero() {
                            continue;
                        }

                        assignments.push(RewardAssignment {
                            account,
                            token_address: reward.token_address,
                            amount: earned,
                        });
                    }
                }

                UpdatedDistributions::Rewards(assignments)
            }
        }
    }
}

#[derive(Error, Debug)]
pub enum NewDistributorError {
    #[error("Could not process the campaign's distribution period")]
    ProcessDistributionPeriod(#[source] ProcessDistributionPeriodError),
    #[error("Could not process the campaign's KPI specification")]
    ProcessKpi(#[source] ReadDbError),
}

#[derive(Error, Debug)]
pub enum DistributeError<P: DistributablePosition> {
    #[error("The given update timestamp is outside the distribution period (period from {0} to {1}, update timestamp: {2})")]
    InvalidTimestamp(NaiveDateTime, NaiveDateTime, NaiveDateTime),
    #[error("No updated at field for campaign with id {0}")]
    NoUpdatedAt(B256),
    #[error("Could not get update period duration in seconds")]
    GetUpdatePeriodDuration(#[source] GetElapsedSecondsError),
    #[error("Could not get active liquidity for position {0} for campaign with id {1}")]
    ActiveLiquidity(
        P::Id,
        B256,
        #[source] Box<dyn std::error::Error + Send + Sync>,
    ),
}

pub struct Distributor<P: DistributablePosition> {
    campaign: ProcessableCampaign,
    kpi_measurement: Option<KpiMeasurement>,
    distribution_period: DistributionPeriod,
    distributables: Distributables,
    positions_by_id: HashMap<P::Id, P>,
    staking_contracts: Vec<Address>,
}

impl<P: DistributablePosition> Distributor<P> {
    pub async fn new(
        chain_id: i32,
        db: Arc<Db>,
        campaign: ProcessableCampaign,
        updating_to: NaiveDateTime,
        positions: Vec<P>,
        staking_contracts: Vec<Address>,
    ) -> Result<Self, NewDistributorError> {
        // process distribution period
        let distribution_period = process_distribution_period(&campaign, updating_to)
            .map_err(NewDistributorError::ProcessDistributionPeriod)?;

        // process kpi
        let processed_kpi = process_kpi(
            db.clone(),
            chain_id,
            campaign.pool.address,
            distribution_period.from,
            distribution_period.to,
            campaign.specification.as_ref(),
        )
        .await
        .map_err(NewDistributorError::ProcessKpi)?;

        // get distributables from
        let distributables = match campaign.distributables {
            ProcessableCampaignDistributables::Points(amount) => {
                Distributables::Points(DistributablePoints {
                    amount: amount * distribution_period.distributable_percentage / ONE_MILLION,
                    distributed: HashMap::new(),
                })
            }
            ProcessableCampaignDistributables::Rewards(ref rewards) => Distributables::Rewards(
                rewards
                    .iter()
                    .map(|reward| {
                        let period_reward_amount = reward.amount
                            * distribution_period.distributable_percentage
                            / ONE_MILLION;

                        let distributable_amount = period_reward_amount
                            * processed_kpi.distributable_percentage
                            / ONE_MILLION;

                        let recoverable_amount = period_reward_amount - distributable_amount;

                        let mut distributed = HashMap::new();
                        if !recoverable_amount.is_zero() {
                            distributed.insert(Address::ZERO, recoverable_amount);
                        }

                        DistributableReward {
                            token_address: reward.token_address,
                            amount: distributable_amount,
                            distributed,
                        }
                    })
                    .collect(),
            ),
        };

        Ok(Self {
            campaign,
            kpi_measurement: processed_kpi.measurement,
            distribution_period,
            distributables,
            positions_by_id: positions
                .into_iter()
                .fold(HashMap::new(), |mut acc, position| {
                    acc.insert(position.id(), position);
                    acc
                }),
            staking_contracts,
        })
    }

    pub fn campaign(&mut self) -> &mut ProcessableCampaign {
        &mut self.campaign
    }

    pub fn position(&mut self, id: P::Id) -> Entry<P::Id, P> {
        self.positions_by_id.entry(id)
    }

    pub fn distribute(&mut self, timestamp: NaiveDateTime) -> Result<(), DistributeError<P>> {
        if timestamp < self.distribution_period.from || timestamp > self.distribution_period.to {
            Err(DistributeError::InvalidTimestamp(
                self.distribution_period.from,
                self.distribution_period.to,
                timestamp,
            ))?;
        }

        let last_updated_at = self
            .campaign
            .updated_at
            .ok_or(DistributeError::NoUpdatedAt(self.campaign.id))?;

        let update_period_duration = get_elapsed_seconds(last_updated_at, timestamp)
            .map_err(DistributeError::GetUpdatePeriodDuration)?;
        let period_distributables_percentage =
            f64_to_scaled_u256(update_period_duration / self.distribution_period.duration);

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

        let mut total_active_liquidity = U256::ZERO;
        let mut active_positions = vec![];
        for position in self.positions_by_id.values() {
            let owner = position.owner();

            if self.staking_contracts.contains(&owner) {
                // deling with a staking contract, definitely not an active position
                continue;
            }

            let active_liquidity = position.active_liquidity(&self.campaign).map_err(|err| {
                DistributeError::ActiveLiquidity(position.id(), self.campaign.id, err)
            })?;

            // if the owner of the position is NOT in the default blacklisted addresses AND NOT
            // in the blacklist (if any) AND IN in the whitelist (if any) AND the position's active
            // liquidity is NOT 0, we consider the position as eligible for this period's rewards
            if !DEFAULT_BLACKLISTED_ADDRESSES.contains(&owner)
                && blacklist.is_none_or(|blacklist| !blacklist.contains(&owner))
                && whitelist.is_none_or(|whitelist| whitelist.contains(&owner))
                && !active_liquidity.is_zero()
            {
                total_active_liquidity += active_liquidity;
                active_positions.push(ActivePosition {
                    owner,
                    liquidity: active_liquidity,
                });
            }
        }

        if active_positions.is_empty() {
            self.distributables
                .mark_for_recovery(period_distributables_percentage);
        } else {
            for active_position in active_positions.iter() {
                self.distributables.distribute(
                    active_position.owner,
                    period_distributables_percentage,
                    active_position.liquidity,
                    total_active_liquidity,
                );
            }
        }

        self.campaign.updated_at = Some(timestamp);

        Ok(())
    }

    pub fn finalize(mut self) -> Result<FinalizedDistributionsBundle, DistributeError<P>> {
        self.distribute(self.distribution_period.to)?;

        Ok(FinalizedDistributionsBundle {
            campaign: self.campaign,
            positions: self
                .positions_by_id
                .into_values()
                .map(|position| position.into())
                .collect(),
            distributions: self.distributables.finalize(),
            kpi_measurement: self.kpi_measurement,
        })
    }
}

fn f64_to_scaled_u256(value: f64) -> U256 {
    U256::from(f64::trunc(value * 1_000_000.0) as u64)
}

#[derive(Error, Debug)]
pub enum GetElapsedSecondsError {
    #[error("The duration from the given from to the given to is negative")]
    Negative,
}

pub fn get_elapsed_seconds(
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

#[derive(Error, Debug)]
pub enum ProcessDistributionPeriodError {
    #[error("Could not get campaign duration in seconds")]
    GetCampaignDuration(#[source] GetElapsedSecondsError),
    #[error("Could not get campaign's last updated at value")]
    NoUpdatedAt,
    #[error("Could not determine the campaign's update period duration")]
    UpdatePeriodDuration(#[source] GetElapsedSecondsError),
}

struct DistributionPeriod {
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub duration: f64,
    pub distributable_percentage: U256,
}

fn process_distribution_period(
    campaign: &ProcessableCampaign,
    updating_to: NaiveDateTime,
) -> Result<DistributionPeriod, ProcessDistributionPeriodError> {
    let campaign_duration = get_elapsed_seconds(campaign.from, campaign.to)
        .map_err(ProcessDistributionPeriodError::GetCampaignDuration)?;

    let updating_from = campaign
        .updated_at
        .ok_or(ProcessDistributionPeriodError::NoUpdatedAt)?;
    let updating_to = updating_to.min(campaign.to);
    let update_period_duration = get_elapsed_seconds(updating_from, updating_to)
        .map_err(ProcessDistributionPeriodError::UpdatePeriodDuration)?;

    Ok(DistributionPeriod {
        from: updating_from,
        to: updating_to,
        duration: update_period_duration,
        distributable_percentage: f64_to_scaled_u256(update_period_duration / campaign_duration),
    })
}

struct ProcessedKpi {
    measurement: Option<KpiMeasurement>,
    distributable_percentage: U256,
}

async fn process_kpi(
    db: Arc<Db>,
    chain_id: i32,
    pool_address: Address,
    from: NaiveDateTime,
    to: NaiveDateTime,
    specification: Option<&Specification>,
) -> Result<ProcessedKpi, ReadDbError> {
    if let Some(kpi) = specification.and_then(|specification| specification.kpi.as_ref()) {
        let goal_reached_percentage =
            reached_goal_percentage(db.clone(), &kpi.goal, chain_id, pool_address, from, to)
                .await?;

        let minimum_payout_percentage = kpi.minimum_payout_percentage.unwrap_or(0.0);
        let kpi_bound_percentage = 1.0 - minimum_payout_percentage;
        let kpi_reached_percentage = kpi_bound_percentage * goal_reached_percentage.clamp(0.0, 1.0);
        let distributable_percentage =
            f64_to_scaled_u256(minimum_payout_percentage + kpi_reached_percentage);

        Ok(ProcessedKpi {
            measurement: Some(KpiMeasurement {
                from,
                to,
                percentage: goal_reached_percentage,
            }),
            distributable_percentage,
        })
    } else {
        Ok(ProcessedKpi {
            measurement: None,
            distributable_percentage: ONE_MILLION,
        })
    }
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
