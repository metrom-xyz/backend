use std::collections::HashMap;

use alloy::primitives::U256;
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        address::Address,
        chain_type::ChainType,
        merkle_tree::RewardAssignment,
        positions::{Positions, PositionsExt, TokenizedVaultPositionExt},
    },
};

use crate::{
    constants::DEFAULT_BLACKLISTED_ADDRESSES,
    tasks::campaigns::process::DistributionPeriod,
    types::campaigns::{
        Distributions, KpiMeasurement, PointAssignment, ProcessableDistributables,
        ProcessableTargetedCampaign,
    },
    utils::{f64_to_scaled_u256, get_elapsed_seconds},
};

pub trait DistributablePosition<T>: TokenizedVaultPositionExt {
    fn owner(&self) -> Address;

    fn active_weight(&self, campaign: &ProcessableTargetedCampaign<T>) -> anyhow::Result<U256>;
}

#[derive(Debug)]
pub struct FinalizedDistributionsBundle<T, P: DistributablePosition<T>> {
    pub campaign: ProcessableTargetedCampaign<T>,
    pub positions: Positions<P>,
    pub distributions: Distributions,
    pub kpi_measurement: Option<KpiMeasurement>,
}

#[derive(Debug)]
pub struct DistributableReward {
    pub token_address: Address,
    pub amount: U256,
    pub distributed: HashMap<Address, U256>,
}

#[derive(Debug)]
pub struct DistributablePoints {
    pub amount: U256,
    pub distributed: HashMap<Address, U256>,
}

#[derive(Debug)]
pub enum Distributables {
    Rewards(Vec<DistributableReward>),
    Points(DistributablePoints),
}

impl Distributables {
    pub fn distribute(
        &mut self,
        to: Address,
        period_percentage: U256,
        partition_weight: U256,
        position_active_weight: U256,
        total_active_weight: U256,
    ) {
        let base_numerator = period_percentage * partition_weight * position_active_weight;
        let base_denominator = U256_1_000_000 * U256_1_000_000 * total_active_weight;

        match self {
            Distributables::Points(points) => {
                *points.distributed.entry(to).or_default() +=
                    points.amount * base_numerator / base_denominator;
            }
            Distributables::Rewards(rewards) => {
                for reward in rewards.iter_mut() {
                    *reward.distributed.entry(to).or_default() +=
                        reward.amount * base_numerator / base_denominator;
                }
            }
        }
    }

    pub fn mark_for_recovery(
        &mut self,
        chain_type: ChainType,
        period_percentage: U256,
        partition_weight: U256,
    ) {
        match self {
            Distributables::Points(_) => {
                // points cannot be recovered
            }
            Distributables::Rewards(rewards) => {
                for reward in rewards.iter_mut() {
                    *reward
                        .distributed
                        .entry(chain_type.zero_address())
                        .or_default() += reward.amount * period_percentage * partition_weight
                        / (U256_1_000_000 * U256_1_000_000);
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
pub struct Distributor<T, P: DistributablePosition<T>> {
    chain_type: ChainType,
    campaign: ProcessableTargetedCampaign<T>,
    kpi_measurement: Option<KpiMeasurement>,
    distribution_period: DistributionPeriod,
    distributables: Distributables,
    positions: Positions<P>,
    whitelist: Option<Vec<Address>>,
    blacklist: Option<Vec<Address>>,
}

impl<T, P: DistributablePosition<T>> Distributor<T, P> {
    pub async fn new(
        chain_type: ChainType,
        campaign: ProcessableTargetedCampaign<T>,
        distribution_period: DistributionPeriod,
        positions: Positions<P>,
        processed_kpi: Option<ProcessedKpi>,
        whitelist: Option<Vec<Address>>,
        blacklist: Option<Vec<Address>>,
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
                            * processed_kpi
                                .as_ref()
                                .map(|kpi| kpi.distributable_percentage)
                                .unwrap_or(U256_1_000_000)
                            / U256_1_000_000;

                        let recoverable_amount = period_reward_amount - distributable_amount;

                        let mut distributed = HashMap::new();
                        if !recoverable_amount.is_zero() {
                            distributed.insert(chain_type.zero_address(), recoverable_amount);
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
            chain_type,
            campaign,
            kpi_measurement: processed_kpi.and_then(|kpi| kpi.measurement),
            distribution_period,
            distributables,
            positions,
            whitelist,
            blacklist,
        }
    }

    pub fn positions(&mut self) -> &mut Positions<P> {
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

        let update_period_duration = get_elapsed_seconds(last_updated_at, timestamp)
            .with_context(|| format!(
                "Could not get elapsed seconds from last updated at {last_updated_at} and update timestamp {timestamp}"
            ))?;
        let period_distributables_percentage =
            f64_to_scaled_u256(update_period_duration / self.distribution_period.duration);

        let mut total_active_weight = U256::ZERO;
        let mut active_positions: HashMap<Address, U256> = HashMap::new();
        for position in self.positions.resolved() {
            let owner = position.owner();

            let active_weight = position.active_weight(&self.campaign).with_context(|| {
                format!(
                    "Could not get active weight for position with id {}",
                    position.id()
                )
            })?;

            // if the owner of the position is NOT in the default blacklisted addresses AND NOT
            // in the blacklist (if any) AND IN in the whitelist (if any) AND the position's active
            // weight is NOT 0, we consider the position as eligible for this period's rewards
            if !DEFAULT_BLACKLISTED_ADDRESSES.contains(&owner)
                && self
                    .blacklist
                    .as_ref()
                    .is_none_or(|blacklist| !blacklist.contains(&owner))
                && self
                    .whitelist
                    .as_ref()
                    .is_none_or(|whitelist| whitelist.contains(&owner))
                && !active_weight.is_zero()
            {
                total_active_weight += active_weight;
                *active_positions.entry(owner).or_default() += active_weight;
            }
        }

        if active_positions.is_empty() {
            self.distributables.mark_for_recovery(
                self.chain_type,
                period_distributables_percentage,
                U256_1_000_000,
            );
        } else {
            for (owner, weight) in active_positions.into_iter() {
                self.distributables.distribute(
                    owner,
                    period_distributables_percentage,
                    U256_1_000_000,
                    weight,
                    total_active_weight,
                );
            }
        }

        self.campaign.updated_at = Some(timestamp);

        Ok(())
    }

    pub fn finalize(mut self) -> anyhow::Result<FinalizedDistributionsBundle<T, P>> {
        self.distribute(self.distribution_period.to)?;

        Ok(FinalizedDistributionsBundle {
            campaign: self.campaign,
            positions: self.positions,
            distributions: self.distributables.finalize(),
            kpi_measurement: self.kpi_measurement,
        })
    }
}
