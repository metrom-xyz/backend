use std::collections::HashMap;

use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{address::Address, chain_type::ChainType, specification::Distribution},
};

use crate::{
    tasks::campaigns::process::DistributionPeriod,
    types::campaigns::{Assignment, Campaign},
    utils::{checked_div, checked_mul, checked_mul_div},
};

#[derive(Debug)]
pub struct Assignable {
    asset: Option<Address>,
    amount: U256,
    allocated: HashMap<Address, U256>,
}

#[derive(Debug)]
pub struct Assigner(Vec<Assignable>);

impl Assigner {
    pub fn new(
        chain_type: ChainType,
        campaign: &mut Campaign,
        distribution_period: &DistributionPeriod,
        distributable_percentage: U256,
    ) -> anyhow::Result<Self> {
        let distribution_mode = campaign
            .specification
            .as_ref()
            .and_then(|specification| specification.distribution.as_ref())
            .unwrap_or(&Distribution::Variable);

        let mut assignables = vec![];
        for distributable in &mut campaign.distributables {
            let period_reward_amount = checked_mul_div(
                distributable.amount,
                distribution_period.distributable_percentage,
                U256_1_000_000,
            )
            .context("Could not calculate period total reward amount")?;

            let distributable_amount = checked_div(
                checked_mul([
                    distributable.amount,
                    distribution_period.distributable_percentage,
                    distributable_percentage,
                ])
                .context("Could not calculate period distributable amount")?,
                U256_1_000_000 * U256_1_000_000,
            )
            .context("Could not calculate period distributable amount")?;

            let mut recoverable_amount = U256::ZERO;
            match distribution_mode {
                Distribution::Variable | Distribution::Kpi(_) => {
                    distributable.remaining = distributable
                        .remaining
                        .checked_sub(period_reward_amount)
                        .context("Underflow in remaining (KPI)")?;

                    recoverable_amount += period_reward_amount - distributable_amount;
                }
                Distribution::Fixed(_) => {
                    distributable.remaining = distributable
                        .remaining
                        .checked_sub(distributable_amount)
                        .context("Underflow in remaining (fixed APR)")?;
                }
            };

            if distribution_period.to == campaign.to {
                recoverable_amount += distributable.remaining;
                distributable.remaining = U256::ZERO;
            }

            let mut allocated = HashMap::new();
            if !recoverable_amount.is_zero() {
                allocated.insert(chain_type.zero_address(), recoverable_amount);
            }

            assignables.push(Assignable {
                asset: if distributable.asset.is_zero() {
                    None
                } else {
                    Some(distributable.asset)
                },
                amount: distributable_amount,
                allocated,
            });
        }

        Ok(Self(assignables))
    }

    pub fn distribute(
        &mut self,
        to: Address,
        period_percentage: U256,
        partition_weight: U256,
        partitioned_position_weight: U256,
        partitioned_total_weight: U256,
    ) -> anyhow::Result<()> {
        if partitioned_total_weight.is_zero() {
            return Ok(());
        }

        let numerator = checked_mul([
            period_percentage,
            partition_weight,
            partitioned_position_weight,
        ])
        .context("Could not calculate numerator while distributing: overflow")?;

        let denominator =
            checked_mul([U256_1_000_000, U256_1_000_000, partitioned_total_weight])
                .context("Could not calculate denominator while distributing: overflow")?;

        for assignable in &mut self.0 {
            let numerator = checked_mul([assignable.amount, numerator])
                .context("Could not multiply numerator by amount while distributing: overflow")?;

            *assignable.allocated.entry(to).or_default() += checked_div(numerator, denominator)
                .context("Could not calculate distributable amount")?;
        }

        Ok(())
    }

    pub fn recover(
        &mut self,
        chain_type: ChainType,
        period_percentage: U256,
    ) -> anyhow::Result<()> {
        if period_percentage.is_zero() {
            return Ok(());
        }

        for assignable in &mut self.0 {
            // let's ignore points here, as recovering those just does not make sense
            if assignable.asset.is_some() {
                *assignable
                    .allocated
                    .entry(chain_type.zero_address())
                    .or_default() +=
                    checked_mul_div(assignable.amount, period_percentage, U256_1_000_000)
                        .context("Could not calculate recoverable amount")?;
            }
        }

        Ok(())
    }

    pub fn finalize(self) -> Vec<Assignment> {
        let mut assignments = vec![];
        for assignable in self.0 {
            for (account, amount) in assignable.allocated {
                if !amount.is_zero() {
                    assignments.push(Assignment {
                        asset: assignable.asset,
                        account,
                        amount,
                    });
                }
            }
        }
        assignments
    }
}
