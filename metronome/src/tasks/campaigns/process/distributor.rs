use std::{collections::HashMap, fmt::Display, hash::Hash};

use alloy::primitives::{Address, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::{
    constants::U256_1_000_000,
    types::merkle_tree::RewardAssignment,
    utils::{f64_to_scaled_u256, get_elapsed_seconds},
};

use crate::{
    constants::DEFAULT_BLACKLISTED_ADDRESSES,
    types::campaigns::{
        Distributions, KpiMeasurement, PointAssignment, ProcessableDistributables,
        ProcessableTargetedCampaign,
    },
};

use super::distribution_period::DistributionPeriod;

pub trait DistributablePosition<G> {
    type Id: Hash + Eq + Display;

    fn id(&self) -> Self::Id;

    fn owner(&self) -> Address;

    fn active_weight(&self, campaign: &ProcessableTargetedCampaign<G>) -> anyhow::Result<U256>;
}

pub trait DistributablePositions<G> {
    type Position: DistributablePosition<G>;

    fn resolved(&mut self) -> Vec<&Self::Position>;
}

#[derive(Debug)]
struct ActivePosition {
    pub owner: Address,
    pub weight: U256,
}

#[derive(Debug)]
pub struct FinalizedDistributionsBundle<G, P> {
    pub campaign: ProcessableTargetedCampaign<G>,
    pub positions: P,
    pub distributions: Distributions,
    pub kpi_measurement: Option<KpiMeasurement>,
}

#[derive(Debug)]
struct DistributableReward {
    token_address: Address,
    amount: U256,
    distributed: HashMap<Address, U256>,
}

#[derive(Debug)]
struct DistributablePoints {
    amount: U256,
    distributed: HashMap<Address, U256>,
}

#[derive(Debug)]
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
                        / U256_1_000_000
                        / total_active_weight;
            }
            Distributables::Rewards(rewards) => {
                for reward in rewards.iter_mut() {
                    *reward.distributed.entry(to).or_default() +=
                        reward.amount * period_percentage * position_active_weight
                            / U256_1_000_000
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
                        reward.amount * period_percentage / U256_1_000_000;
                }
            }
        }
    }

    pub fn finalize(self) -> Distributions {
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

                Distributions::Points(assignments)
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

                Distributions::Rewards(assignments)
            }
        }
    }
}

#[derive(Debug)]
pub struct ProcessedKpi {
    pub measurement: Option<KpiMeasurement>,
    pub distributable_percentage: U256,
}

#[derive(Debug)]
pub struct Distributor<G, P: DistributablePositions<G>> {
    campaign: ProcessableTargetedCampaign<G>,
    kpi_measurement: Option<KpiMeasurement>,
    distribution_period: DistributionPeriod,
    distributables: Distributables,
    positions: P,
}

impl<G, P: DistributablePositions<G>> Distributor<G, P> {
    pub async fn new(
        campaign: ProcessableTargetedCampaign<G>,
        distribution_period: DistributionPeriod,
        positions: P,
        processed_kpi: ProcessedKpi,
    ) -> Self {
        // get distributables
        let distributables = match campaign.distributables {
            ProcessableDistributables::Points(amount) => {
                Distributables::Points(DistributablePoints {
                    amount: amount * distribution_period.distributable_percentage / U256_1_000_000,
                    distributed: HashMap::new(),
                })
            }
            ProcessableDistributables::Rewards(ref rewards) => Distributables::Rewards(
                rewards
                    .iter()
                    .map(|reward| {
                        let period_reward_amount = reward.amount
                            * distribution_period.distributable_percentage
                            / U256_1_000_000;

                        let distributable_amount = period_reward_amount
                            * processed_kpi.distributable_percentage
                            / U256_1_000_000;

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
            positions,
        }
    }

    pub fn campaign(&mut self) -> &mut ProcessableTargetedCampaign<G> {
        &mut self.campaign
    }

    pub fn positions(&mut self) -> &mut P {
        &mut self.positions
    }

    pub fn distribute(&mut self, timestamp: NaiveDateTime) -> anyhow::Result<()> {
        if timestamp < self.distribution_period.from || timestamp > self.distribution_period.to {
            anyhow::bail!(
                "The given update timestamp is outside the distribution period (period from {} to {}, update timestamp: {})",
                self.distribution_period.from,
                self.distribution_period.to,
                timestamp
            );
        }

        let last_updated_at = self.campaign.updated_at.with_context(|| {
            format!(
                "No updated at field for campaign with id {}",
                self.campaign.id,
            )
        })?;

        let update_period_duration = get_elapsed_seconds(last_updated_at, timestamp)?;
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
        for position in self.positions.resolved() {
            let owner = position.owner();

            let active_weight = position.active_weight(&self.campaign).with_context(|| {
                format!(
                    "Could not get active weight for position with id {}",
                    position.id()
                )
            })?;
            println!("ACTIVE WEIGHT: {}", active_weight);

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

        println!("TOTAL ACTIVE WEIGHT: {}", total_active_weight);

        if active_positions.is_empty() {
            println!("ACTIVE POSITIONS IS EMPTY, MARKING FOR RECOVERY");
            self.distributables
                .mark_for_recovery(period_distributables_percentage);
        } else {
            for active_position in active_positions.iter() {
                println!(
                    "DISTRIBUTING TO ACTIVE POSITION OWNER BY: {}, {} {} {}",
                    active_position.owner,
                    period_distributables_percentage,
                    active_position.weight,
                    total_active_weight
                );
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

    pub fn finalize(mut self) -> anyhow::Result<FinalizedDistributionsBundle<G, P>> {
        self.distribute(self.distribution_period.to)?;

        Ok(FinalizedDistributionsBundle {
            campaign: self.campaign,
            positions: self.positions,
            distributions: self.distributables.finalize(),
            kpi_measurement: self.kpi_measurement,
        })
    }
}
