mod assigner;

use std::collections::HashMap;

use alloy::primitives::U256;
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        address::Address,
        chain_type::ChainType,
        positions::{
            BaseWeightedPositions, BridgedWeightedPositions, ConcentratedAmmPoolLiquidityPositions,
            Positions,
        },
    },
};

use crate::{
    constants::DEFAULT_BLACKLISTED_ADDRESSES,
    tasks::campaigns::process::distributor::assigner::Assigner,
    types::campaigns::{
        Campaign, DistributablePosition, DistributionPeriod, KpiMeasurement, ProcessedBundle,
        StoreableCampaignTarget, StoreablePositions, UpdatedPositions,
    },
    utils::{checked_mul_div, get_elapsed_seconds},
};

impl StoreablePositions for BaseWeightedPositions {
    fn into_updated(self) -> UpdatedPositions {
        UpdatedPositions::BaseWeighted(self)
    }
}

impl StoreablePositions for BridgedWeightedPositions {
    fn into_updated(self) -> UpdatedPositions {
        UpdatedPositions::BridgedWeighted(self)
    }
}

impl StoreablePositions for ConcentratedAmmPoolLiquidityPositions {
    fn into_updated(self) -> UpdatedPositions {
        UpdatedPositions::ConcentratedAmmPoolLiquidity(self)
    }
}

#[derive(Debug)]
pub struct ProcessedKpi {
    pub measurement: Option<KpiMeasurement>,
    pub distributable_percentage: U256,
}

#[derive(Debug)]
pub struct Distributor<T, const PARTITIONS: usize, P: DistributablePosition<T, PARTITIONS>> {
    chain_type: ChainType,
    campaign: Campaign,
    target: T,
    kpi_measurement: Option<KpiMeasurement>,
    distribution_period: DistributionPeriod,
    partition_weights: [U256; PARTITIONS],
    assigner: Assigner,
    positions: Positions<P>,
    whitelist: Option<Vec<Address>>,
    blacklist: Option<Vec<Address>>,
}

impl<T: StoreableCampaignTarget, const PARTITIONS: usize, P: DistributablePosition<T, PARTITIONS>>
    Distributor<T, PARTITIONS, P>
{
    #[allow(clippy::too_many_arguments)]
    pub async fn new(
        chain_type: ChainType,
        mut campaign: Campaign,
        target: T,
        distribution_period: DistributionPeriod,
        partition_weights: [U256; PARTITIONS],
        positions: Positions<P>,
        processed_kpi: Option<ProcessedKpi>,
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

        let kpi_multiplier = processed_kpi
            .as_ref()
            .map(|kpi| kpi.distributable_percentage)
            .unwrap_or(U256_1_000_000);
        let kpi_measurement = processed_kpi.and_then(|kpi| kpi.measurement);

        let assigner = Assigner::new(
            chain_type,
            distribution_period,
            &mut campaign.distributables,
            kpi_multiplier,
        )
        .context("Could not instantiate assigned")?;

        Ok(Self {
            chain_type,
            campaign,
            target,
            kpi_measurement,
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
        Positions<P>: StoreablePositions,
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
