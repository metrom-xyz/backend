mod assigner;

use std::{collections::HashMap, sync::Arc, time::Duration};

use alloy::primitives::U256;
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::{
    constants::{F64_SECONDS_IN_YEAR, U256_1_000_000},
    types::{
        address::Address,
        chain_type::ChainType,
        positions::{
            BaseWeightedPositions, BridgedWeightedPositions, ConcentratedAmmPoolLiquidityPositions,
            Positions,
        },
        specification::{Distribution, KpiDistribution, KpiGoal},
    },
};

use crate::{
    constants::DEFAULT_BLACKLISTED_ADDRESSES,
    tasks::campaigns::process::distributor::assigner::Assigner,
    types::campaigns::{
        Campaign, DistributablePosition, DistributionPeriod, FixedAprData, KpiMeasurement,
        ProcessableCampaignTarget, ProcessablePositions, ProcessedBundle, UpdatedPositions,
    },
    utils::{checked_mul_div, f64_to_ppm, get_elapsed_seconds, ppm_to_f64},
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

impl ProcessablePositions for BaseWeightedPositions {
    fn into_updated(self) -> UpdatedPositions {
        UpdatedPositions::BaseWeighted(self)
    }
}

impl ProcessablePositions for BridgedWeightedPositions {
    fn into_updated(self) -> UpdatedPositions {
        UpdatedPositions::BridgedWeighted(self)
    }
}

impl ProcessablePositions for ConcentratedAmmPoolLiquidityPositions {
    fn into_updated(self) -> UpdatedPositions {
        UpdatedPositions::ConcentratedAmmPoolLiquidity(self)
    }
}

#[derive(Debug)]
pub struct DistributionModifier {
    pub kpi_measurement: Option<KpiMeasurement>,
    pub distributable_percentage: U256,
}

#[derive(Debug)]
pub struct Distributor<T, const PARTITIONS: usize, P: DistributablePosition<T, PARTITIONS>> {
    chain_type: ChainType,
    campaign: Campaign,
    target: T,
    kpi_measurement: Option<KpiMeasurement>,
    pub distribution_period: DistributionPeriod,
    partition_weights: [U256; PARTITIONS],
    assigner: Assigner,
    positions: Positions<P>,
    whitelist: Option<Vec<Address>>,
    blacklist: Option<Vec<Address>>,
}

impl<T: ProcessableCampaignTarget, const PARTITIONS: usize, P: DistributablePosition<T, PARTITIONS>>
    Distributor<T, PARTITIONS, P>
{
    #[allow(clippy::too_many_arguments)]
    pub async fn new(
        chain_type: ChainType,
        chain_id: i32,
        db: Arc<Db>,
        mut campaign: Campaign,
        target: T,
        mut distribution_period: DistributionPeriod,
        partition_weights: [U256; PARTITIONS],
        positions: Positions<P>,
        fixed_apr_data: Option<FixedAprData>,
        whitelist: Option<Vec<Address>>,
        blacklist: Option<Vec<Address>>,
    ) -> anyhow::Result<Self> {
        let total_partitions_weight = partition_weights
            .iter()
            .fold(U256::ZERO, |acc, partition_weight| acc + partition_weight);
        if total_partitions_weight > U256_1_000_000 {
            anyhow::bail!(
                "Total partitions weight is {} for campaigns with id {}, expected a maximum of a million",
                total_partitions_weight,
                campaign.id
            )
        }

        let distribution_modifier = process_distribution_modifier(
            db,
            chain_type,
            chain_id,
            &mut distribution_period,
            &mut campaign,
            &target,
            fixed_apr_data
        )
            .await
            .with_context(|| format!(
                "Could not proces distribution modifier for campaign with id {} in chain with type {} and id {}",
                campaign.id,
                chain_type,
                chain_id
            ))?;

        let assigner = Assigner::new(
            chain_type,
            &mut campaign,
            &distribution_period,
            distribution_modifier.distributable_percentage,
        )
        .context("Could not instantiate assigned")?;

        Ok(Self {
            chain_type,
            campaign,
            target,
            kpi_measurement: distribution_modifier.kpi_measurement,
            distribution_period,
            partition_weights,
            assigner,
            positions,
            whitelist,
            blacklist,
        })
    }

    pub fn campaign(&mut self) -> &mut Campaign {
        &mut self.campaign
    }

    pub fn target(&mut self) -> &mut T {
        &mut self.target
    }

    pub fn positions(&mut self) -> &mut Positions<P> {
        &mut self.positions
    }

    pub fn set_positions(&mut self, positions: Positions<P>) {
        self.positions = positions;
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

        if self.distribution_period.duration.is_zero() {
            self.campaign.updated_at = Some(timestamp);
            return Ok(());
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
        let distribution_period_percentage = checked_mul_div(
            update_period_duration,
            U256_1_000_000,
            self.distribution_period.duration,
        )
        .context("Could not calculate distribution period percentage")?;

        let mut partitioned_total_weights = [U256::ZERO; PARTITIONS];
        let mut active_positions: HashMap<Address, [U256; PARTITIONS]> = HashMap::new();

        // process standalone positions
        for position in self.positions.standalone.values() {
            if let Some(partitioned_weights) =
                self.process_position(position).with_context(|| {
                    format!(
                        "Could not process standalone position with id {}",
                        position.id()
                    )
                })?
            {
                let active_position_weight = active_positions
                    .entry(position.owner())
                    .or_insert_with(|| [U256::ZERO; PARTITIONS]);
                for i in 0..PARTITIONS {
                    partitioned_total_weights[i] += partitioned_weights[i];
                    active_position_weight[i] += partitioned_weights[i];
                }
            }
        }

        // process tokenized vaults (if any)
        for vault in self.positions.tokenized_vaults.values() {
            let mut total_vault_partitioned_weights = [U256::ZERO; PARTITIONS];
            for underlying in vault.underlying_positions_iter() {
                if let Some(partitioned_weights) =
                    self.process_position(underlying).with_context(|| {
                        format!(
                            "Could not process tokenized vault underlying position with id {}",
                            underlying.id()
                        )
                    })?
                {
                    for i in 0..PARTITIONS {
                        partitioned_total_weights[i] += partitioned_weights[i];
                        total_vault_partitioned_weights[i] += partitioned_weights[i];
                    }
                }
            }

            for position in vault.positions_iter() {
                let active_position_weight = active_positions
                    .entry(position.owner)
                    .or_insert_with(|| [U256::ZERO; PARTITIONS]);
                for i in 0..PARTITIONS {
                    active_position_weight[i] += checked_mul_div(
                        total_vault_partitioned_weights[i],
                        position.shares,
                        vault.total_shares(),
                    )
                    .context(
                        "Could not calculate active position weight for tokenized vault position",
                    )?;
                }
            }
        }

        if active_positions.is_empty() {
            self.assigner
                .recover(self.chain_type, distribution_period_percentage)
                .context("Could not recover rewards")?;
        } else {
            for (owner, partitioned_weights) in active_positions {
                for i in 0..PARTITIONS {
                    self.assigner
                        .distribute(
                            owner,
                            distribution_period_percentage,
                            self.partition_weights[i],
                            partitioned_weights[i],
                            partitioned_total_weights[i],
                        )
                        .context("Could not distribute rewards or points")?;
                }
            }
        }

        self.campaign.updated_at = Some(timestamp);

        Ok(())
    }

    fn process_position(&self, position: &P) -> anyhow::Result<Option<[U256; PARTITIONS]>> {
        let owner = position.owner();

        if DEFAULT_BLACKLISTED_ADDRESSES.contains(&owner)
            || self
                .blacklist
                .as_ref()
                .is_some_and(|blacklist| blacklist.contains(&owner))
            || self
                .whitelist
                .as_ref()
                .is_some_and(|whitelist| !whitelist.contains(&owner))
        {
            return Ok(None);
        };

        let weights = position
            .weights(&self.campaign, &self.target, self.partition_weights)
            .with_context(|| {
                format!(
                    "Could not get partitioned weights for position with id {}",
                    position.id()
                )
            })?;

        Ok(if weights.iter().any(|weight| !weight.is_zero()) {
            Some(weights)
        } else {
            None
        })
    }

    pub fn finalize(mut self) -> anyhow::Result<ProcessedBundle>
    where
        Positions<P>: ProcessablePositions,
    {
        self.distribute(self.distribution_period.to)?;

        Ok(ProcessedBundle {
            campaign: self.campaign,
            target: self.target.wrap_for_update(),
            positions: self.positions.into_updated(),
            assignments: self.assigner.finalize(),
            additional_whitelist: self.whitelist,
            additional_blacklist: self.blacklist,
            kpi_measurement: self.kpi_measurement,
        })
    }
}

pub async fn process_distribution_modifier<T: ProcessableCampaignTarget>(
    db: Arc<Db>,
    chain_type: ChainType,
    chain_id: i32,
    distribution_period: &mut DistributionPeriod,
    campaign: &mut Campaign,
    target: &T,
    fixed_apr_data: Option<FixedAprData>,
) -> anyhow::Result<DistributionModifier> {
    if let Some(ref specification) = campaign.specification
        && let Some(ref distribution) = specification.distribution
    {
        let out = match distribution {
            Distribution::Kpi(kpi) => process_kpi_distribution_modifier(
                chain_type,
                chain_id,
                db,
                distribution_period,
                kpi,
                target,
            ).await
                .with_context(|| format!(
                    "Could not process KPI distribution modifier for campaign with id {} in chain with type {} and id {}",
                    campaign.id,
                    chain_type,
                    chain_id
                ))?,
            Distribution::Fixed(fixed) => process_fixed_distribution_modifier(
                distribution_period,
                campaign,
                fixed.apr,
                fixed_apr_data.with_context(|| format!("No fixed APR data found for campaign with id {} in chain with type {} and id {}", campaign.id, chain_type, chain_id))?,
            ).await
                .with_context(|| format!(
                    "Could not process fixed distribution modifier for campaign with id {} in chain with type {} and id {}",
                    campaign.id,
                    chain_type,
                    chain_id
                ))?,
            Distribution::Variable => DistributionModifier {
                kpi_measurement: None,
                distributable_percentage: U256_1_000_000
            },
        };

        Ok(out)
    } else {
        Ok(DistributionModifier {
            kpi_measurement: None,
            distributable_percentage: U256_1_000_000,
        })
    }
}

pub async fn process_kpi_distribution_modifier<T: ProcessableCampaignTarget>(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    distribution_period: &DistributionPeriod,
    kpi: &KpiDistribution,
    target: &T,
) -> anyhow::Result<DistributionModifier> {
    let goal_reached_percentage = match kpi.goal {
        KpiGoal::RangePoolTvl {
            lower_usd_target,
            upper_usd_target,
        } => {
            let measurement = target
                .kpi_measurement(chain_type, chain_id, db, distribution_period)
                .await?;

            if let Some(measurement) = measurement {
                let total_range = upper_usd_target - lower_usd_target;
                let reached_range = measurement - lower_usd_target;
                reached_range / total_range
            } else {
                // Something went wrong here, as there is no average measurement... we
                // just distribute everything to LPs as a fallback
                1.0
            }
        }
    };

    let minimum_payout_percentage = kpi.minimum_payout_percentage.unwrap_or(0.0);
    let kpi_bound_percentage = 1.0 - minimum_payout_percentage;
    let kpi_reached_percentage = kpi_bound_percentage * goal_reached_percentage.clamp(0.0, 1.0);
    let distributable_percentage = f64_to_ppm(minimum_payout_percentage + kpi_reached_percentage);

    Ok(DistributionModifier {
        kpi_measurement: Some(KpiMeasurement {
            from: distribution_period.from,
            to: distribution_period.to,
            percentage: goal_reached_percentage,
        }),
        distributable_percentage,
    })
}

pub async fn process_fixed_distribution_modifier(
    distribution_period: &mut DistributionPeriod,
    campaign: &mut Campaign,
    targeted_apr: f64,
    fixed_apr_data: FixedAprData,
) -> anyhow::Result<DistributionModifier> {
    let required_usd_per_second = (targeted_apr * fixed_apr_data.usd_tvl) / F64_SECONDS_IN_YEAR;
    let period_duration_seconds =
        ((distribution_period.to - distribution_period.from).num_seconds()) as f64;
    let required_usd_for_period = required_usd_per_second * period_duration_seconds;
    let remaining_usd = fixed_apr_data.remaining_rewards_usd_value;

    let distributable_percentage = if remaining_usd < required_usd_for_period {
        // Not enough rewards, shorten the campaign duration

        let max_duration_seconds = (remaining_usd / required_usd_per_second).floor() as u64;
        let new_to = distribution_period.from + Duration::from_secs(max_duration_seconds);

        distribution_period.to = new_to;
        distribution_period.duration =
            U256::from((distribution_period.to - distribution_period.from).num_seconds());
        campaign.to = new_to;

        U256_1_000_000
    } else {
        // Enough rewards, but scale distribution proportionally compared to the base amount

        let base_rewards = fixed_apr_data.total_rewards_usd_value
            * ppm_to_f64(distribution_period.distributable_percentage)?;

        f64_to_ppm(required_usd_for_period / base_rewards)
    };

    Ok(DistributionModifier {
        kpi_measurement: None,
        distributable_percentage,
    })
}
