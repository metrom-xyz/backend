use std::{
    collections::{hash_map::Entry, HashMap},
    fmt::Display,
    hash::Hash,
};

use alloy::primitives::{address, Address, B256, U256};
use chrono::NaiveDateTime;
use metrom_commons::{
    types::merkle_tree::RewardAssignment,
    utils::{f64_to_scaled_u256, get_elapsed_seconds, GetElapsedSecondsError},
};
use ruint::uint;
use thiserror::Error;

use crate::db::campaigns::{
    KpiMeasurement, PointAssignment, Position, ProcessableCampaignDistributables,
    TargetedProcessableCampaign, UpdatedDistributions,
};

use super::distribution_period::DistributionPeriod;

pub static ONE_MILLION: U256 = uint!(1_000_000_U256);
static DEFAULT_BLACKLISTED_ADDRESSES: [Address; 2] = [
    address!("0000000000000000000000000000000000000000"),
    address!("000000000000000000000000000000000000dead"),
];

pub trait DistributablePosition<G>: Into<Position> {
    type Id: Hash + Eq + Display;

    fn id(&self) -> Self::Id;

    fn owner(&self) -> Address;

    fn active_weight(
        &self,
        campaign: &TargetedProcessableCampaign<G>,
    ) -> Result<U256, Box<dyn std::error::Error + Send + Sync>>;
}

struct ActivePosition {
    pub owner: Address,
    pub weight: U256,
}

pub struct FinalizedDistributionsBundle<G> {
    pub campaign: TargetedProcessableCampaign<G>,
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
        position_active_weight: U256,
        total_active_weight: U256,
    ) {
        match self {
            Distributables::Points(points) => {
                *points.distributed.entry(to).or_default() +=
                    points.amount * period_percentage * position_active_weight
                        / ONE_MILLION
                        / total_active_weight;
            }
            Distributables::Rewards(rewards) => {
                for reward in rewards.iter_mut() {
                    *reward.distributed.entry(to).or_default() +=
                        reward.amount * period_percentage * position_active_weight
                            / ONE_MILLION
                            / total_active_weight;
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

pub struct ProcessedKpi {
    pub measurement: Option<KpiMeasurement>,
    pub distributable_percentage: U256,
}

#[derive(Error, Debug)]
pub enum DistributeError<G, P: DistributablePosition<G>> {
    #[error("The given update timestamp is outside the distribution period (period from {0} to {1}, update timestamp: {2})")]
    InvalidTimestamp(NaiveDateTime, NaiveDateTime, NaiveDateTime),
    #[error("No updated at field for campaign with id {0}")]
    NoUpdatedAt(B256),
    #[error("Could not get update period duration in seconds")]
    GetUpdatePeriodDuration(#[source] GetElapsedSecondsError),
    #[error("Could not get active weight for position {0} for campaign with id {1}")]
    ActiveWeight(
        P::Id,
        B256,
        #[source] Box<dyn std::error::Error + Send + Sync>,
    ),
}

pub struct Distributor<G, P: DistributablePosition<G>> {
    campaign: TargetedProcessableCampaign<G>,
    kpi_measurement: Option<KpiMeasurement>,
    distribution_period: DistributionPeriod,
    distributables: Distributables,
    positions_by_id: HashMap<P::Id, P>,
    staking_contracts: Vec<Address>,
}

impl<G, P: DistributablePosition<G>> Distributor<G, P> {
    pub async fn new(
        campaign: TargetedProcessableCampaign<G>,
        distribution_period: DistributionPeriod,
        positions: Vec<P>,
        staking_contracts: Vec<Address>,
        processed_kpi: ProcessedKpi,
    ) -> Self {
        // get distributables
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

        Self {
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
        }
    }

    pub fn campaign(&mut self) -> &mut TargetedProcessableCampaign<G> {
        &mut self.campaign
    }

    pub fn position(&mut self, id: P::Id) -> Entry<P::Id, P> {
        self.positions_by_id.entry(id)
    }

    pub fn distribute(&mut self, timestamp: NaiveDateTime) -> Result<(), DistributeError<G, P>> {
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

        let mut total_active_weight = U256::ZERO;
        let mut active_positions = vec![];
        for position in self.positions_by_id.values() {
            let owner = position.owner();

            if self.staking_contracts.contains(&owner) {
                // deling with a staking contract, definitely not an active position
                continue;
            }

            let active_weight = position.active_weight(&self.campaign).map_err(|err| {
                DistributeError::ActiveWeight(position.id(), self.campaign.id, err)
            })?;

            // if the owner of the position is NOT in the default blacklisted addresses AND NOT
            // in the blacklist (if any) AND IN in the whitelist (if any) AND the position's active
            // weight is NOT 0, we consider the position as eligible for this period's rewards
            if !DEFAULT_BLACKLISTED_ADDRESSES.contains(&owner)
                && blacklist.is_none_or(|blacklist| !blacklist.contains(&owner))
                && whitelist.is_none_or(|whitelist| whitelist.contains(&owner))
                && !active_weight.is_zero()
            {
                total_active_weight += active_weight;
                active_positions.push(ActivePosition {
                    owner,
                    weight: active_weight,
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
                    active_position.weight,
                    total_active_weight,
                );
            }
        }

        self.campaign.updated_at = Some(timestamp);

        Ok(())
    }

    pub fn finalize(mut self) -> Result<FinalizedDistributionsBundle<G>, DistributeError<G, P>> {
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
