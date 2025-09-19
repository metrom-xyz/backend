use std::collections::HashMap;

use alloy::primitives::{Bytes, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        address::Address,
        amm::Amm,
        chain_type::ChainType,
        positions::{
            ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions,
            PositionsExt, TokenizedVaultPosition,
        },
        specification::PriceRange,
    },
};
use metrom_data_sources::{
    encode_carbon_order_id,
    traits::{
        Update,
        alm::TokenizedVaultUpdateEvent,
        amm::{
            carbon_liquidity::CarbonAmmPoolUpdateEvent,
            concentrated_liquidity::ConcentratedAmmPoolUpdateEvent,
        },
    },
};
use tracing::Instrument;

use crate::{
    constants::DEFAULT_BLACKLISTED_ADDRESSES,
    tasks::campaigns::process::{
        distribution_period::DistributionPeriod,
        distributor::{
            DistributablePoints, DistributablePosition, DistributableReward, Distributables,
            FinalizedDistributionsBundle, ProcessedKpi,
        },
        updates_processor::UpdatesProcessor,
    },
    types::campaigns::{
        KpiMeasurement, ProcessableAmmPool, ProcessableDistributables, ProcessableTargetedCampaign,
    },
    utils::{f64_to_scaled_u256, get_elapsed_seconds},
};

pub trait DistributableConcentratedLiquidityPosition:
    DistributablePosition<ProcessableAmmPool>
{
    fn id(&self) -> Bytes;

    fn is_active(&self, current_pool_tick: i32) -> bool;

    fn token0_weight(
        &self,
        amm: Amm,
        current_pool_tick: i32,
        current_pool_sqrt_price_x96: U256,
    ) -> anyhow::Result<U256>;

    fn token1_weight(
        &self,
        amm: Amm,
        current_pool_tick: i32,
        current_pool_sqrt_price_x96: U256,
    ) -> anyhow::Result<U256>;

    fn liquidity_weight(&self, price_range: Option<&PriceRange>) -> anyhow::Result<U256>;
}

#[derive(Debug)]
pub struct Distributor {
    chain_type: ChainType,
    campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
    kpi_measurement: Option<KpiMeasurement>,
    distribution_period: DistributionPeriod,
    distributables: Distributables,
    positions: ConcentratedAmmPoolLiquidityPositions,
    whitelist: Option<Vec<Address>>,
    blacklist: Option<Vec<Address>>,
}

impl Distributor {
    pub async fn new(
        chain_type: ChainType,
        campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
        distribution_period: DistributionPeriod,
        positions: ConcentratedAmmPoolLiquidityPositions,
        processed_kpi: ProcessedKpi,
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
                            * processed_kpi.distributable_percentage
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
            kpi_measurement: processed_kpi.measurement,
            distribution_period,
            distributables,
            positions,
            whitelist,
            blacklist,
        }
    }

    pub fn campaign(&mut self) -> &mut ProcessableTargetedCampaign<ProcessableAmmPool> {
        &mut self.campaign
    }

    pub fn positions(&mut self) -> &mut ConcentratedAmmPoolLiquidityPositions {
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

        let price_range = self
            .campaign
            .specification
            .as_ref()
            .and_then(|specification| specification.price_range.as_ref());
        let current_pool_tick = self
            .campaign
            .target
            .tick
            .context("Missing tick state on concentrated AMM pool target")?;
        let current_pool_sqrt_price_x96 = self
            .campaign
            .target
            .sqrt_price_x96
            .context("Missing sqrt price x96 state on concentrated AMM pool target")?;

        struct Weights {
            token0: U256,
            token1: U256,
            liquidity: U256,
        }

        let reward_partitions = if let Some(specification) = self.campaign.specification.as_ref() {
            if let Some(weighting) = specification.weighting.as_ref() {
                Weights {
                    token0: weighting.token0.try_into()?,
                    token1: weighting.token1.try_into()?,
                    liquidity: weighting.liquidity.try_into()?,
                }
            } else {
                Weights {
                    token0: U256::ZERO,
                    token1: U256::ZERO,
                    liquidity: U256_1_000_000,
                }
            }
        } else {
            Weights {
                token0: U256::ZERO,
                token1: U256::ZERO,
                liquidity: U256_1_000_000,
            }
        };

        let mut total_active_weight = Weights {
            token0: U256::ZERO,
            token1: U256::ZERO,
            liquidity: U256::ZERO,
        };
        let mut active_positions: HashMap<Address, Weights> = HashMap::new();
        for position in self.positions.resolved() {
            let owner = position.owner();

            if !position.is_active(current_pool_tick)
                || DEFAULT_BLACKLISTED_ADDRESSES.contains(&owner)
                || self
                    .blacklist
                    .as_ref()
                    .is_some_and(|blacklist| blacklist.contains(&owner))
                || self
                    .whitelist
                    .as_ref()
                    .is_some_and(|whitelist| !whitelist.contains(&owner))
            {
                continue;
            }

            if !reward_partitions.token0.is_zero() {
                let token0_weight = position
                    .token0_weight(
                        self.campaign.target.amm,
                        current_pool_tick,
                        current_pool_sqrt_price_x96,
                    )
                    .with_context(|| {
                        format!(
                            "Could not get token0 weight for position with id {}",
                            position.id()
                        )
                    })?;

                total_active_weight.token0 += token0_weight;
                active_positions
                    .entry(owner)
                    .or_insert(Weights {
                        token0: U256::ZERO,
                        token1: U256::ZERO,
                        liquidity: U256::ZERO,
                    })
                    .token0 += token0_weight;
            }

            if !reward_partitions.token1.is_zero() {
                let token1_weight = position
                    .token1_weight(
                        self.campaign.target.amm,
                        current_pool_tick,
                        current_pool_sqrt_price_x96,
                    )
                    .with_context(|| {
                        format!(
                            "Could not get token1 weight for position with id {}",
                            position.id()
                        )
                    })?;

                total_active_weight.token1 += token1_weight;
                active_positions
                    .entry(owner)
                    .or_insert(Weights {
                        token0: U256::ZERO,
                        token1: U256::ZERO,
                        liquidity: U256::ZERO,
                    })
                    .token1 += token1_weight;
            }

            if !reward_partitions.liquidity.is_zero() {
                let liquidity_weight =
                    position.liquidity_weight(price_range).with_context(|| {
                        format!(
                            "Could not get liquidity weight for position with id {}",
                            position.id()
                        )
                    })?;
                total_active_weight.liquidity += liquidity_weight;
                active_positions
                    .entry(owner)
                    .or_insert(Weights {
                        token0: U256::ZERO,
                        token1: U256::ZERO,
                        liquidity: U256::ZERO,
                    })
                    .liquidity += liquidity_weight;
            }
        }

        if total_active_weight.token0.is_zero() {
            self.distributables.mark_for_recovery(
                self.chain_type,
                period_distributables_percentage,
                reward_partitions.token0,
            );
        }

        if total_active_weight.token1.is_zero() {
            self.distributables.mark_for_recovery(
                self.chain_type,
                period_distributables_percentage,
                reward_partitions.token1,
            );
        }

        if total_active_weight.liquidity.is_zero() {
            self.distributables.mark_for_recovery(
                self.chain_type,
                period_distributables_percentage,
                reward_partitions.liquidity,
            );
        }

        for (owner, weights) in active_positions.into_iter() {
            if !total_active_weight.token0.is_zero() {
                self.distributables.distribute(
                    owner,
                    period_distributables_percentage,
                    reward_partitions.token0,
                    weights.token0,
                    total_active_weight.token0,
                );
            }
            if !total_active_weight.token1.is_zero() {
                self.distributables.distribute(
                    owner,
                    period_distributables_percentage,
                    reward_partitions.token1,
                    weights.token1,
                    total_active_weight.token1,
                );
            }

            if !total_active_weight.liquidity.is_zero() {
                self.distributables.distribute(
                    owner,
                    period_distributables_percentage,
                    reward_partitions.liquidity,
                    weights.liquidity,
                    total_active_weight.liquidity,
                );
            }
        }

        self.campaign.updated_at = Some(timestamp);

        Ok(())
    }

    pub fn finalize(
        mut self,
    ) -> anyhow::Result<
        FinalizedDistributionsBundle<ProcessableAmmPool, ConcentratedAmmPoolLiquidityPosition>,
    > {
        self.distribute(self.distribution_period.to)?;

        Ok(FinalizedDistributionsBundle {
            campaign: self.campaign,
            positions: self.positions,
            distributions: self.distributables.finalize(),
            kpi_measurement: self.kpi_measurement,
        })
    }
}

impl DistributablePosition<ProcessableAmmPool> for ConcentratedAmmPoolLiquidityPosition {
    fn owner(&self) -> Address {
        self.owner
    }

    fn active_weight(
        &self,
        _: &ProcessableTargetedCampaign<ProcessableAmmPool>,
    ) -> anyhow::Result<U256> {
        Ok(U256::ZERO)
    }
}

impl DistributableConcentratedLiquidityPosition for ConcentratedAmmPoolLiquidityPosition {
    fn id(&self) -> Bytes {
        self.id.clone()
    }

    fn is_active(&self, current_pool_tick: i32) -> bool {
        self.lower_tick <= current_pool_tick && self.upper_tick >= current_pool_tick
    }

    fn token0_weight(
        &self,
        amm: Amm,
        current_pool_tick: i32,
        current_pool_sqrt_price_x96: U256,
    ) -> anyhow::Result<U256> {
        Ok(self
            .token_tvls(amm, current_pool_tick, current_pool_sqrt_price_x96)?
            .unwrap_or((U256::ZERO, U256::ZERO))
            .0)
    }

    fn token1_weight(
        &self,
        amm: Amm,
        current_pool_tick: i32,
        current_pool_sqrt_price_x96: U256,
    ) -> anyhow::Result<U256> {
        Ok(self
            .token_tvls(amm, current_pool_tick, current_pool_sqrt_price_x96)?
            .unwrap_or((U256::ZERO, U256::ZERO))
            .1)
    }

    fn liquidity_weight(&self, price_range: Option<&PriceRange>) -> anyhow::Result<U256> {
        let price_range_liquidity_multiplier = if let Some(price_range) = price_range {
            let lower_bound = price_range.from.max(self.lower_tick);
            let upper_bound = price_range.to.min(self.upper_tick);

            if self.lower_tick >= price_range.from && self.upper_tick <= price_range.to {
                // the position is fully in the incentivized range, return its full weight
                U256_1_000_000
            } else if self.upper_tick <= price_range.from
                || self.lower_tick >= price_range.to
                || lower_bound > upper_bound
            {
                // the position is completely outside the incentivized range, nullify it
                U256::ZERO
            } else {
                // the position is only partially in the incentivized range, its weight multiplier will have
                // to be < 1, and its weight reduced
                let intersecting_range: U256 =
                    (upper_bound - lower_bound).try_into().with_context(|| format!("Could not compute intersecting tick range ({lower_bound} -> {upper_bound})"))?;

                let full_range: U256 = (self.upper_tick - self.lower_tick)
                    .try_into()
                    .with_context(|| {
                        format!(
                            "Could not compute full tick range ({} -> {})",
                            self.lower_tick, self.upper_tick
                        )
                    })?;

                intersecting_range * U256_1_000_000 / full_range
            }
        } else {
            U256_1_000_000
        };

        Ok(self.liquidity * price_range_liquidity_multiplier / U256_1_000_000)
    }
}

pub struct ConcentratedLiquidityUpdatesProcessor(Distributor);

impl ConcentratedLiquidityUpdatesProcessor {
    pub async fn new(
        chain_type: ChainType,
        campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
        distribution_period: DistributionPeriod,
        positions: ConcentratedAmmPoolLiquidityPositions,
        processed_kpi: ProcessedKpi,
        whitelist: Option<Vec<Address>>,
        blacklist: Option<Vec<Address>>,
    ) -> Self {
        Self(
            Distributor::new(
                chain_type,
                campaign,
                distribution_period,
                positions,
                processed_kpi,
                whitelist,
                blacklist,
            )
            .in_current_span()
            .await,
        )
    }
}

impl
    UpdatesProcessor<
        ProcessableAmmPool,
        ConcentratedAmmPoolLiquidityPosition,
        ConcentratedAmmPoolUpdateEvent,
    > for ConcentratedLiquidityUpdatesProcessor
{
    fn process_update(
        &mut self,
        update: Update<ConcentratedAmmPoolUpdateEvent>,
    ) -> anyhow::Result<()> {
        self.0.distribute(update.timestamp)?;

        let positions = self.0.positions();

        match update.event {
            ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                position_id,
                owner,
                lower_tick,
                upper_tick,
                delta,
                tokenized_vault_id,
            } => match positions.base_position_by_id(&position_id) {
                Some(position) => {
                    let absolute_delta: U256 = delta.abs().try_into()?;
                    if delta.is_negative() {
                        position.liquidity = position
                            .liquidity
                            .checked_sub(absolute_delta)
                            .with_context(|| {
                                format!(
                                    "Tried to burn more than allowed on position with id {}",
                                    position.id
                                )
                            })?;
                    } else {
                        position.liquidity += absolute_delta;
                    }
                }
                None => {
                    let resolved_delta: U256 = delta.try_into().with_context(|| {
                        format!(
                            "Negative delta for new position with id {position_id} for owner {owner}",
                        )
                    })?;

                    positions.insert_base(ConcentratedAmmPoolLiquidityPosition {
                        id: position_id,
                        owner,
                        liquidity: resolved_delta,
                        lower_tick,
                        upper_tick,
                        tokenized_vault_id,
                    });
                }
            },
            ConcentratedAmmPoolUpdateEvent::LiquidityTransfer { position_id, to } => {
                // here we don't throw if we don't find the position as it might have been blacklisted
                // for example
                if let Some(position) = positions.base_position_by_id(&position_id) {
                    position.owner = to;
                }
            }
            ConcentratedAmmPoolUpdateEvent::SwapChange {
                tick,
                sqrt_price_x96,
            } => {
                let target = &mut self.0.campaign().target;
                target.tick = Some(tick);
                target.sqrt_price_x96 = Some(sqrt_price_x96);
            }
            ConcentratedAmmPoolUpdateEvent::TokenizedVault(update) => match update {
                TokenizedVaultUpdateEvent::LiquidityChange {
                    vault_id,
                    owner,
                    delta,
                } => {
                    if let Some(tokenized_vault) = positions.tokenized_vault_by_id(&vault_id) {
                        if let Some(position) = tokenized_vault.position_by_owner(&owner) {
                            let absolute_delta: U256 = delta.abs().try_into()?;
                            if delta.is_negative() {
                                position.shares = position
                                .shares
                                .checked_sub(absolute_delta)
                                .with_context(|| {
                                    format!(
                                        "Tried to burn more than allowed on tokenized vault position for owner {owner}"
                                    )
                                })?;
                            } else {
                                position.shares += absolute_delta;
                            }
                        } else {
                            let resolved_delta: U256 = delta.try_into().with_context(|| {
                            format!(
                                "Negative delta for new tokenized vault position for owner {owner}"
                            )
                        })?;

                            tokenized_vault.insert_position(TokenizedVaultPosition {
                                owner,
                                shares: resolved_delta,
                                vault_id,
                            });
                        }
                    }
                }
                TokenizedVaultUpdateEvent::LiquidityTransfer {
                    vault_id,
                    owner,
                    to,
                    amount,
                } => {
                    if let Some(tokenized_vault) = positions.tokenized_vault_by_id(&vault_id) {
                        if let Some(position) = tokenized_vault.position_by_owner(&owner) {
                            position.shares -= amount;
                        } else {
                            return Err(anyhow::anyhow!(
                                "No source position owned by {owner} while processing a liquidity transfer event"
                            ));
                        }

                        if let Some(position) = tokenized_vault.position_by_owner(&to) {
                            position.shares += amount;
                        } else {
                            tokenized_vault.insert_position(TokenizedVaultPosition {
                                owner: to,
                                shares: amount,
                                vault_id,
                            });
                        }
                    }
                }
            },
        };

        Ok(())
    }

    fn finalize(
        self,
    ) -> anyhow::Result<
        FinalizedDistributionsBundle<ProcessableAmmPool, ConcentratedAmmPoolLiquidityPosition>,
    > {
        self.0.finalize()
    }
}

// handle carbon updates
impl
    UpdatesProcessor<
        ProcessableAmmPool,
        ConcentratedAmmPoolLiquidityPosition,
        CarbonAmmPoolUpdateEvent,
    > for ConcentratedLiquidityUpdatesProcessor
{
    fn process_update(&mut self, update: Update<CarbonAmmPoolUpdateEvent>) -> anyhow::Result<()> {
        self.0.distribute(update.timestamp)?;

        let positions = self.0.positions();

        match update.event {
            CarbonAmmPoolUpdateEvent::StrategyChange {
                id,
                owner,
                order0,
                order1,
            } => {
                let order0_id = encode_carbon_order_id(id.clone(), 0);
                let liquidity0 = if order0.active {
                    order0.liquidity
                } else {
                    U256::ZERO
                };
                match positions.base_position_by_id(&order0_id) {
                    Some(position) => {
                        position.owner = owner;
                        position.lower_tick = order0.lower_tick;
                        position.upper_tick = order0.upper_tick;
                        position.liquidity = liquidity0;
                    }
                    None => {
                        positions.insert_base(ConcentratedAmmPoolLiquidityPosition {
                            id: order0_id,
                            owner,
                            lower_tick: order0.lower_tick,
                            upper_tick: order0.upper_tick,
                            liquidity: liquidity0,
                            tokenized_vault_id: None,
                        });
                    }
                };

                let order1_id = encode_carbon_order_id(id.clone(), 1);
                let liquidity1 = if order1.active {
                    order1.liquidity
                } else {
                    U256::ZERO
                };
                match positions.base_position_by_id(&order1_id) {
                    Some(position) => {
                        position.owner = owner;
                        position.lower_tick = order1.lower_tick;
                        position.upper_tick = order1.upper_tick;
                        position.liquidity = liquidity1;
                    }
                    None => {
                        positions.insert_base(ConcentratedAmmPoolLiquidityPosition {
                            id: order1_id,
                            owner,
                            lower_tick: order1.lower_tick,
                            upper_tick: order1.upper_tick,
                            liquidity: liquidity1,
                            tokenized_vault_id: None,
                        });
                    }
                };
            }
            CarbonAmmPoolUpdateEvent::StrategyTransfer { id, to } => {
                // here we don't throw if we don't find the orders as they might have been blacklisted
                // for example

                if let Some(position) =
                    positions.base_position_by_id(&encode_carbon_order_id(id.clone(), 0))
                {
                    position.owner = to;
                }

                if let Some(position) =
                    positions.base_position_by_id(&encode_carbon_order_id(id.clone(), 1))
                {
                    position.owner = to;
                }
            }
            CarbonAmmPoolUpdateEvent::StrategyDelete(id) => {
                // here we just set liquidity to zero for both the deleted strategy's orders

                if let Some(position) =
                    positions.base_position_by_id(&encode_carbon_order_id(id.clone(), 0))
                {
                    position.liquidity = U256::ZERO;
                }

                if let Some(position) =
                    positions.base_position_by_id(&encode_carbon_order_id(id.clone(), 1))
                {
                    position.liquidity = U256::ZERO;
                }
            }
            CarbonAmmPoolUpdateEvent::TickChange(new_tick) => {
                self.0.campaign().target.tick = Some(new_tick);
            }
        };

        Ok(())
    }

    fn finalize(
        self,
    ) -> anyhow::Result<
        FinalizedDistributionsBundle<ProcessableAmmPool, ConcentratedAmmPoolLiquidityPosition>,
    > {
        self.0.finalize()
    }
}

#[cfg(test)]
mod test {
    use std::sync::Arc;

    use alloy::primitives::B256;
    use chrono::DateTime;
    use metrom_commons::types::{
        amm::Amm,
        specification::{KpiGoal, KpiSpecification, PriceRange, Specification, Weighting},
    };

    use crate::{
        tasks::campaigns::process::amm_pool_liquidity::process_kpi,
        test_concentrated_liquidity_updates_processor_scenario,
        types::campaigns::{ProcessableAmmPool, ProcessableDistributables, Reward},
    };

    #[mockall_double::double]
    use crate::db::Db;

    use super::*;

    #[tokio::test]
    async fn test_success_no_liquidity() {
        let reward_token_address = Address::random();
        let owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token_address,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: None,
            updates: [
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None
                    }
                }
            ],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: reward_token_address,
                            amount: "5000000000000000000".parse().unwrap()
                        },
                        {
                            account: owner,
                            token_address: reward_token_address,
                            amount: "5000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_no_liquidity_points() {
        let owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: Some("10000000000000000000".parse::<U256>().unwrap()),
            rewards: [],
            mocked_average_tvl: None,
            updates: [
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 0,
                    matches: []
                },
                points_distributions: {
                    length: 1,
                    matches: [{
                        account: owner,
                        amount: "5000000000000000000".parse().unwrap()
                    }]
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_points() {
        let reward_token = Address::random();
        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: Some("10000000000000000000".parse::<U256>().unwrap()),
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 0,
                    matches: []
                },
                points_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_rewards() {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 4,
                    matches: [
                        {
                            account: first_owner,
                            token_address: first_reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: second_reward_token,
                            amount: "1500000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: first_reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: second_reward_token,
                            amount: "500000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_no_measurements() {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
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
                    price_range: None,
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(None),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(1.0),
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements() {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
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
                    price_range: None,
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(50.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(0.5),
                rewards_distributions: {
                    length: 3,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: reward_token,
                            amount: "5000000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "3750000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "1250000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements() {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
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
                    price_range: None,
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(None),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(1.0),
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements() {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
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
                    price_range: None,
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(50.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(0.5),
                rewards_distributions: {
                    length: 3,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "5625000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "1875000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound()
     {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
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
                    price_range: None,
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(50.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(-0.5),
                rewards_distributions: {
                    length: 1,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: reward_token,
                            amount: "10000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound()
     {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification:  Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: Some(KpiSpecification {
                        minimum_payout_percentage: None,
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 100.0,
                            upper_usd_target: 200.0,
                        },
                    }),
                    price_range: None,
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(200.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(1.0),
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound()
     {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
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
                    price_range: None,
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(200.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(1.0),
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound()
     {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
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
                    price_range: None,
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(250.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(1.5),
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_no_measurements_multiple_rewards()
     {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: Some(KpiSpecification {
                        minimum_payout_percentage: None,
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 0.0,
                            upper_usd_target: 200.0,
                        },
                    }),
                    price_range: None,
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(None),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(1.0),
                rewards_distributions: {
                    length: 4,
                    matches: [
                        {
                            account: first_owner,
                            token_address: first_reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: second_reward_token,
                            amount: "1500000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: first_reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: second_reward_token,
                            amount: "500000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_multiple_rewards()
     {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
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
                    price_range: None,
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(50.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(0.5),
                rewards_distributions: {
                    length: 6,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: first_reward_token,
                            amount: "5000000000000000000".parse().unwrap()
                        },
                        {
                            account: Address::ZERO_B160,
                            token_address: second_reward_token,
                            amount: "1000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: first_reward_token,
                            amount: "3750000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: second_reward_token,
                            amount: "750000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: first_reward_token,
                            amount: "1250000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: second_reward_token,
                            amount: "250000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements_multiple_rewards()
     {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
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
                    price_range: None,
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(None),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(1.0),
                rewards_distributions: {
                    length: 4,
                    matches: [
                        {
                            account: first_owner,
                            token_address: first_reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: second_reward_token,
                            amount: "1500000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: first_reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: second_reward_token,
                            amount: "500000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements_multiple_review()
     {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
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
                    price_range: None,
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(50.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        tokenized_vault_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(0.5),
                rewards_distributions: {
                    length: 6,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: first_reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: Address::ZERO_B160,
                            token_address: second_reward_token,
                            amount: "500000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: first_reward_token,
                            amount: "5625000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: second_reward_token,
                            amount: "1125000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: first_reward_token,
                            amount: "1875000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: second_reward_token,
                            amount: "375000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound_multiple_rewards()
     {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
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
                    price_range: None,
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(50.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            tokenized_vault_id: None,
                        },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            tokenized_vault_id: None,
                        },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(-0.5),
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: first_reward_token,
                            amount: "10000000000000000000".parse().unwrap()
                        },
                        {
                            account: Address::ZERO_B160,
                            token_address: second_reward_token,
                            amount: "2000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound_multiple_rewards()
     {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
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
                    price_range: None,
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(100.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            tokenized_vault_id: None,
                        },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            tokenized_vault_id: None,
                        },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(0.0),
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: first_reward_token,
                            amount: "10000000000000000000".parse().unwrap()
                        },
                        {
                            account: Address::ZERO_B160,
                            token_address: second_reward_token,
                            amount: "2000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound_multiple_rewards()
     {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: Some(KpiSpecification {
                        minimum_payout_percentage: Some(0.5),
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 100.0,
                            upper_usd_target: 200.0,
                        },
                    }),
                    price_range: None,
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(200.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            tokenized_vault_id: None,
                        },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            tokenized_vault_id: None,
                        },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(1.0),
                rewards_distributions: {
                    length: 4,
                    matches: [
                        {
                            account: first_owner,
                            token_address: first_reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: second_reward_token,
                            amount: "1500000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: first_reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: second_reward_token,
                            amount: "500000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound_multiple_rewards()
     {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: Some(KpiSpecification {
                        minimum_payout_percentage: Some(0.5),
                        goal: KpiGoal::RangePoolTvl {
                            lower_usd_target: 100.0,
                            upper_usd_target: 200.0,
                        },
                    }),
                    price_range: None,
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [
                {
                    token_address: first_reward_token,
                    amount: "10000000000000000000".parse().unwrap()
                },
                {
                    token_address: second_reward_token,
                    amount: "2000000".parse().unwrap()
                }
            ],
            mocked_average_tvl: Some(Some(250.0)),
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            tokenized_vault_id: None,
                        },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ONE,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            tokenized_vault_id: None,
                        },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(1.5),
                rewards_distributions: {
                    length: 4,
                    matches: [
                        {
                            account: first_owner,
                            token_address: first_reward_token,
                            amount: "7500000000000000000".parse().unwrap()
                        },
                        {
                            account: first_owner,
                            token_address: second_reward_token,
                            amount: "1500000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: first_reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: second_reward_token,
                            amount: "500000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_price_range_rewards() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: None,
                    price_range: Some(PriceRange {
                        from: -1,
                        to: 1
                    }),
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                // this one should have full weight as the range matches with
                // the incentivized subrange
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -1,
                    upper_tick: 1,
                    tokenized_vault_id: None,
                },
                // this one should have reduced weight due to the wide range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -10,
                    upper_tick: 10,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "9090909090909090909".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "909090909090909090".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_price_range_rewards_not_fully_contained_range() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: None,
                    price_range: Some(PriceRange {
                        from: 0,
                        to: 100
                    }),
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some(25),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                // this position is only 50% into the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -25,
                    upper_tick: 25,
                    tokenized_vault_id: None,
                },
                // this position is only 75% into the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 25,
                    upper_tick: 125,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "4000000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "6000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_multiple_price_range_rewards_not_fully_contained_range_remove_event() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: None,
                    price_range: Some(PriceRange {
                        from: 0,
                        to: 100
                    }),
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some(25),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                // this position is only 50% into the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -25,
                    upper_tick: 25,
                    tokenized_vault_id: None,
                },
                // this position is only 75% into the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 25,
                    upper_tick: 125,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [
                // simulate a full liq removal at second 5 for the second position
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: Bytes::from_static(&[1u8]),
                            owner: second_owner,
                            delta: "-5000000000000000000".parse().unwrap(),
                            lower_tick: 25,
                            upper_tick: 125,
                            tokenized_vault_id: None,
                        }
                }
            ],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "7000000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "3000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_single_reward_non_overlapping_price_range() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: None,
                    price_range: Some(PriceRange {
                        from: 0,
                        to: 100
                    }),
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                // this position is entirely below the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -25,
                    upper_tick: -10,
                    tokenized_vault_id: None,
                },
                // this position is entirely above the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 125,
                    upper_tick: 150,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 1,
                    matches: [
                        {
                            account: Address::ZERO_B160,
                            token_address: reward_token,
                            amount: "10000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_single_reward_fully_contained_price_range() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: None,
                    price_range: Some(PriceRange {
                        from: 0,
                        to: 100
                    }),
                    weighting: None
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some(25),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                // these positions are both fully contained in the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 25,
                    upper_tick: 50,
                    tokenized_vault_id: None,
                },
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 0,
                    upper_tick: 100,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "5000000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "5000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_generic_conditions_alm_strategy() {
        let reward_token = Address::random();
        let tokenized_vault_id = Bytes::from_static(&[0u8, 1u8, 2u8, 3u8]);
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();
        let third_owner = "0x0000000000000000000000000000000000000003"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: None,
                    price_range: None,
                    weighting: None
                }),
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -100,
                    upper_tick: 100,
                    tokenized_vault_id: None,
                },
                // The ALM strategy's underlying position
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -1000,
                    upper_tick: 2000,
                    tokenized_vault_id: Some(tokenized_vault_id.clone())
                }
            ],
            tokenized_vault_positions: [
                TokenizedVaultPosition {
                    owner: second_owner,
                    shares: "800000".parse().unwrap(),
                    vault_id: tokenized_vault_id.clone()
                },
                TokenizedVaultPosition {
                    owner: third_owner,
                    shares: "200000".parse().unwrap(),
                    vault_id: tokenized_vault_id
                }
            ],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 3,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "5000000000000000000".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "4000000000000000000".parse().unwrap()
                        },
                        {
                            account: third_owner,
                            token_address: reward_token,
                            amount: "1000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_single_reward_position_on_one_tick() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: None,
                    price_range: Some(PriceRange {
                        from: 0,
                        to: 100
                    }),
                    weighting: None
                }),
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 0,
                    upper_tick: 0,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 1,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "10000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_single_reward_position_with_mixed_weighting() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();
        let third_owner = "0x0000000000000000000000000000000000000003"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: None,
                    price_range: None,
                    weighting: Some(Weighting {
                        token0: 400_000,
                        token1: 400_000,
                        liquidity: 200_000
                    })
                }),
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some(0),
                    sqrt_price_x96: Some("79228162514264337593543950336".parse().unwrap())
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "1343424997544".parse().unwrap(),
                    lower_tick: -300,
                    upper_tick: 300,
                    tokenized_vault_id: None,
                },
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "59303995694557".parse().unwrap(),
                    lower_tick: 0,
                    upper_tick: 10,
                    tokenized_vault_id: None,
                },
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[2u8]),
                    owner: third_owner,
                    liquidity: "100000000000000".parse().unwrap(),
                    lower_tick: -100,
                    upper_tick: -50,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "5655805558234687825".parse().unwrap()
                        },
                        {
                            account: second_owner,
                            token_address: reward_token,
                            amount: "4344194441765312173".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }

    #[tokio::test]
    async fn test_success_single_reward_position_with_additional_whitelist_item() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();
        let third_owner = "0x0000000000000000000000000000000000000003"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: Some(Specification {
                    whitelist: None,
                    blacklist: None,
                    kpi: None,
                    price_range: None,
                    weighting: None
                }),
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some(0),
                    sqrt_price_x96: Some("79228162514264337593543950336".parse().unwrap())
                }
            },
            additional_whitelist_items: [first_owner],
            additional_blacklist_items: [],
            positions: [
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "1000".parse().unwrap(),
                    lower_tick: -300,
                    upper_tick: 300,
                    tokenized_vault_id: None,
                },
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "1000".parse().unwrap(),
                    lower_tick: 0,
                    upper_tick: 10,
                    tokenized_vault_id: None,
                },
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[2u8]),
                    owner: third_owner,
                    liquidity: "1000".parse().unwrap(),
                    lower_tick: -100,
                    upper_tick: 50,
                    tokenized_vault_id: None,
                }
            ],
            tokenized_vault_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 1,
                    matches: [
                        {
                            account: first_owner,
                            token_address: reward_token,
                            amount: "10000000000000000000".parse().unwrap()
                        }
                    ]
                },
                points_distributions: {
                    length: 0,
                    matches: []
                }
            }
        });
    }
}
