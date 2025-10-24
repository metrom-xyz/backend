use std::collections::HashMap;

use alloy::primitives::U256;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{address::Address, chain_type::ChainType, distributable::Distributable},
};

use crate::{tasks::campaigns::process::DistributionPeriod, types::campaigns::Assignment};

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
    ) -> Self {
        let mut assignables = vec![];
        for distributable in distributables {
            let period_reward_amount = distributable.amount
                * distribution_period.distributable_percentage
                / U256_1_000_000;
            // here we don't reuse the period reward amount above due to possible precision issues
            let distributable_amount = (distributable.amount
                * distribution_period.distributable_percentage
                * kpi_multiplier)
                / (U256_1_000_000 * U256_1_000_000);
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

        Self(assignables)
    }

    pub fn distribute(
        &mut self,
        to: Address,
        period_percentage: U256,
        partition_weight: U256,
        partitioned_position_weight: U256,
        partitioned_total_weight: U256,
    ) {
        if partitioned_total_weight.is_zero() {
            return;
        }

        let numerator = period_percentage * partition_weight * partitioned_position_weight;
        let denominator = U256_1_000_000 * U256_1_000_000 * partitioned_total_weight;

        for assignable in &mut self.0 {
            let amount = assignable.amount * numerator / denominator;
            if !amount.is_zero() {
                *assignable.allocated.entry(to).or_default() += amount;
            }
        }
    }

    pub fn recover(
        &mut self,
        chain_type: ChainType,
        period_percentage: U256,
        partition_weight: U256,
    ) {
        let numerator = period_percentage * partition_weight;
        let denominator = U256_1_000_000 * U256_1_000_000;

        for assignable in &mut self.0 {
            // let's ignore points here, as recovering those just does not make sense
            if assignable.asset.is_some() {
                let amount = assignable.amount * numerator / denominator;
                if !amount.is_zero() {
                    *assignable
                        .allocated
                        .entry(chain_type.zero_address())
                        .or_default() += amount;
                }
            }
        }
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
