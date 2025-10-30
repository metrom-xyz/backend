use std::collections::HashMap;

use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::{
    constants::U256_WAD,
    types::{address::Address, chain_type::ChainType, distributable::Distributable},
};

use crate::{
    tasks::campaigns::process::DistributionPeriod,
    types::campaigns::Assignment,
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
        distribution_period: DistributionPeriod,
        distributables: Vec<Distributable>,
        kpi_multiplier: U256,
    ) -> anyhow::Result<Self> {
        let mut assignables = vec![];
        for distributable in distributables {
            let period_reward_amount = checked_mul_div(
                distributable.amount,
                distribution_period.distributable_percentage,
                U256_WAD,
            )
            .context("Could not calculate period total reward amount")?;

            println!(
                "distributable amount: {}, distributable percentage: {}, period reward amount: {}",
                distributable.amount,
                distribution_period.distributable_percentage,
                period_reward_amount
            );

            let distributable_amount = checked_div(
                checked_mul([
                    distributable.amount,
                    distribution_period.distributable_percentage,
                    kpi_multiplier,
                ])
                .context("Could not calculate period distributable amount")?,
                U256_WAD * U256_WAD,
            )
            .context("Could not calculate period distributable amount")?;

            println!(
                "distributable amount: {}, distributable percentage: {}, kpi multiplier: {}, distributable amount: {}",
                distributable.amount,
                distribution_period.distributable_percentage,
                kpi_multiplier,
                distributable_amount
            );

            let recoverable_amount = period_reward_amount - distributable_amount;
            let mut allocated = HashMap::new();
            if !recoverable_amount.is_zero() {
                allocated.insert(chain_type.zero_address(), recoverable_amount);
            }

            assignables.push(Assignable {
                asset: distributable.asset,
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
        println!(
            "DISTRIBUTING WEIGHT: {period_percentage} {partition_weight} {partitioned_position_weight} {partitioned_position_weight}"
        );
        if partitioned_total_weight.is_zero() {
            return Ok(());
        }

        let numerator = checked_mul([
            period_percentage,
            partition_weight,
            partitioned_position_weight,
        ])
        .context("Could not calculate numerator while distributing: overflow")?;

        let denominator = checked_mul([U256_WAD, U256_WAD, partitioned_total_weight])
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
        println!("RECOVERING: {period_percentage}");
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
                    checked_mul_div(assignable.amount, period_percentage, U256_WAD)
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
