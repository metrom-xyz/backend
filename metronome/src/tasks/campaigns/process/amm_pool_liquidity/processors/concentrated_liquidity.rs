use alloy::primitives::{Address, Bytes, U256};
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        positions::{
            AlmStrategyPosition, ConcentratedAmmPoolLiquidityPosition,
            ConcentratedAmmPoolLiquidityPositions,
        },
        updates::{CarbonAmmPoolUpdateEvent, ConcentratedAmmPoolUpdateEvent, Update},
    },
    utils::encode_carbon_order_id,
};
use tracing::Instrument;

use crate::{
    tasks::campaigns::process::{
        distribution_period::DistributionPeriod,
        distributor::{
            DistributablePosition, DistributablePositions, Distributor,
            FinalizedDistributionsBundle, ProcessedKpi,
        },
        updates_processor::UpdatesProcessor,
    },
    types::campaigns::{ProcessableAmmPool, ProcessableTargetedCampaign},
};

impl DistributablePosition<ProcessableAmmPool> for ConcentratedAmmPoolLiquidityPosition {
    type Id = Bytes;

    fn id(&self) -> Self::Id {
        self.id.clone()
    }

    fn owner(&self) -> Address {
        self.owner
    }

    fn active_weight(
        &self,
        campaign: &ProcessableTargetedCampaign<ProcessableAmmPool>,
    ) -> anyhow::Result<U256> {
        let current_tick = campaign
            .target
            .tick
            .context("Missing tick state on concentrated AMM pool target")?;

        // Here we calculate the liquidity multiplier based on the price range spec, if available.
        // In case the overall spec also has weighting setup, we will further adjust the multiplier
        // when analyzing weighting later on
        let price_range_liquidity_multiplier = if let Some(price_range) = campaign
            .specification
            .as_ref()
            .and_then(|specification| specification.price_range.as_ref())
        {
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
        } else if self.lower_tick <= current_tick && self.upper_tick >= current_tick {
            U256_1_000_000
        } else {
            U256::ZERO
        };

        println!(
            "POSITION LOWER TICK: {}, UPPER TICK: {}, POOL CURRENT TICK: {}",
            self.lower_tick, self.upper_tick, current_tick
        );

        println!(
            "PRICE RANGE LIQ MULTIPLIER: {}",
            price_range_liquidity_multiplier
        );

        let liquidity_weight = self.liquidity * price_range_liquidity_multiplier / U256_1_000_000;

        println!("LIQ WEIGHT: {}", price_range_liquidity_multiplier);

        if let Some(weighting) = campaign
            .specification
            .as_ref()
            .and_then(|specification| specification.weighting.as_ref())
        {
            if let Some((token0_tvl, token1_tvl)) = self
                .token_tvls(campaign.target.amm, current_tick)
                .context("Could not get concentrated liquidity position token TVLs")?
            {
                let token0_multiplier: U256 = weighting.token0.try_into()?;
                let token1_multiplier: U256 = weighting.token1.try_into()?;
                let liquidity_multiplier: U256 = weighting.liquidity.try_into()?;

                let liquidity_weight = liquidity_weight * liquidity_multiplier / U256_1_000_000;
                let token0_weight = token0_tvl * token0_multiplier / U256_1_000_000;
                let token1_weight = token1_tvl * token1_multiplier / U256_1_000_000;

                Ok(liquidity_weight + token0_weight + token1_weight)
            } else {
                Ok(liquidity_weight)
            }
        } else {
            Ok(liquidity_weight)
        }
    }
}

impl DistributablePositions<ProcessableAmmPool> for ConcentratedAmmPoolLiquidityPositions {
    type Position = ConcentratedAmmPoolLiquidityPosition;

    fn resolved(&mut self) -> Vec<&Self::Position> {
        self.resolved_positions()
    }
}

pub struct ConcentratedLiquidityUpdatesProcessor(
    Distributor<ProcessableAmmPool, ConcentratedAmmPoolLiquidityPositions>,
);

impl ConcentratedLiquidityUpdatesProcessor {
    pub async fn new(
        campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
        distribution_period: DistributionPeriod,
        positions: ConcentratedAmmPoolLiquidityPositions,
        processed_kpi: ProcessedKpi,
    ) -> Self {
        Self(
            Distributor::new(campaign, distribution_period, positions, processed_kpi)
                .in_current_span()
                .await,
        )
    }
}

impl
    UpdatesProcessor<
        ProcessableAmmPool,
        ConcentratedAmmPoolLiquidityPositions,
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
                alm_strategy_id,
            } => match positions.concentrated_position_by_id(&position_id) {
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
                    let resolved_delta: U256 = delta
                        .try_into()
                        .context("Negative delta for new position")?;

                    positions.insert_concentrated(ConcentratedAmmPoolLiquidityPosition {
                        id: position_id,
                        owner,
                        liquidity: resolved_delta,
                        lower_tick,
                        upper_tick,
                        alm_strategy_id,
                    });
                }
            },
            ConcentratedAmmPoolUpdateEvent::LiquidityTransfer { position_id, to } => {
                // here we don't throw if we don't find the position as it might have been blacklisted
                // for example
                if let Some(position) = positions.concentrated_position_by_id(&position_id) {
                    position.owner = to;
                }
            }
            ConcentratedAmmPoolUpdateEvent::TickChange(new_tick) => {
                self.0.campaign().target.tick = Some(new_tick);
            }
            ConcentratedAmmPoolUpdateEvent::AlmLiquidityChange {
                strategy_id,
                owner,
                delta,
            } => {
                if let Some(alm_strategy) = positions.alm_strategy_by_id(&strategy_id) {
                    if let Some(position) = alm_strategy.position_by_owner(&owner) {
                        let absolute_delta: U256 = delta.abs().try_into()?;
                        if delta.is_negative() {
                            position.liquidity = position
                                .liquidity
                                .checked_sub(absolute_delta)
                                .with_context(|| {
                                    format!(
                                        "Tried to burn more than allowed on ALM position for owner {}",
                                        owner
                                    )
                                })?;
                        } else {
                            position.liquidity += absolute_delta;
                        }
                    } else {
                        let resolved_delta: U256 = delta.try_into().with_context(|| {
                            format!("Negative delta for new ALM position for owner {}", owner)
                        })?;

                        alm_strategy.insert_position(AlmStrategyPosition {
                            owner,
                            liquidity: resolved_delta,
                            strategy_id,
                        });
                    }
                }
            }
            ConcentratedAmmPoolUpdateEvent::AlmLiquidityTransfer {
                strategy_id,
                owner,
                to,
                amount,
            } => {
                if let Some(alm_strategy) = positions.alm_strategy_by_id(&strategy_id) {
                    if let Some(position) = alm_strategy.position_by_owner(&owner) {
                        position.liquidity -= amount;
                    } else {
                        return Err(anyhow::anyhow!("No source position owned by {owner} while processing a liquidity transfer event"));
                    }

                    if let Some(position) = alm_strategy.position_by_owner(&to) {
                        position.liquidity += amount;
                    } else {
                        alm_strategy.insert_position(AlmStrategyPosition {
                            owner: to,
                            liquidity: amount,
                            strategy_id,
                        });
                    }
                }
            }
        };

        Ok(())
    }

    fn finalize(
        self,
    ) -> anyhow::Result<
        FinalizedDistributionsBundle<ProcessableAmmPool, ConcentratedAmmPoolLiquidityPositions>,
    > {
        self.0.finalize()
    }
}

// handle carbon updates
impl
    UpdatesProcessor<
        ProcessableAmmPool,
        ConcentratedAmmPoolLiquidityPositions,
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
                match positions.concentrated_position_by_id(&order0_id) {
                    Some(position) => {
                        position.owner = owner;
                        position.lower_tick = order0.lower_tick;
                        position.upper_tick = order0.upper_tick;
                        position.liquidity = liquidity0;
                    }
                    None => {
                        positions.insert_concentrated(ConcentratedAmmPoolLiquidityPosition {
                            id: order0_id,
                            owner,
                            lower_tick: order0.lower_tick,
                            upper_tick: order0.upper_tick,
                            liquidity: liquidity0,
                            alm_strategy_id: None,
                        });
                    }
                };

                let order1_id = encode_carbon_order_id(id.clone(), 1);
                let liquidity1 = if order1.active {
                    order1.liquidity
                } else {
                    U256::ZERO
                };
                match positions.concentrated_position_by_id(&order1_id) {
                    Some(position) => {
                        position.owner = owner;
                        position.lower_tick = order1.lower_tick;
                        position.upper_tick = order1.upper_tick;
                        position.liquidity = liquidity1;
                    }
                    None => {
                        positions.insert_concentrated(ConcentratedAmmPoolLiquidityPosition {
                            id: order1_id,
                            owner,
                            lower_tick: order1.lower_tick,
                            upper_tick: order1.upper_tick,
                            liquidity: liquidity1,
                            alm_strategy_id: None,
                        });
                    }
                };
            }
            CarbonAmmPoolUpdateEvent::StrategyTransfer { id, to } => {
                // here we don't throw if we don't find the orders as they might have been blacklisted
                // for example

                if let Some(position) =
                    positions.concentrated_position_by_id(&encode_carbon_order_id(id.clone(), 0))
                {
                    position.owner = to;
                }

                if let Some(position) =
                    positions.concentrated_position_by_id(&encode_carbon_order_id(id.clone(), 1))
                {
                    position.owner = to;
                }
            }
            CarbonAmmPoolUpdateEvent::StrategyDelete(id) => {
                // here we just set liquidity to zero for both the deleted strategy's orders

                if let Some(position) =
                    positions.concentrated_position_by_id(&encode_carbon_order_id(id.clone(), 0))
                {
                    position.liquidity = U256::ZERO;
                }

                if let Some(position) =
                    positions.concentrated_position_by_id(&encode_carbon_order_id(id.clone(), 1))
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
        FinalizedDistributionsBundle<ProcessableAmmPool, ConcentratedAmmPoolLiquidityPositions>,
    > {
        self.0.finalize()
    }
}

#[cfg(test)]
mod test {
    use std::sync::Arc;

    use alloy::primitives::B256;
    use chrono::DateTime;
    use metrom_commons::{
        constants::U32_1_000_000,
        types::{
            amm::Amm,
            specification::{KpiGoal, KpiSpecification, PriceRange, Specification, Weighting},
        },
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
            position_type: ConcentratedAmmPoolLiquidityPositions,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None
                    }
                }
            ],
            assertions: {
                kpi_measurement_percentage: None::<f64>,
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: Address::ZERO,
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
            position_type: ConcentratedAmmPoolLiquidityPositions,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
            points: Some("10000000000000000000".parse::<U256>().unwrap()),
            rewards: [],
            mocked_average_tvl: None,
            updates: [
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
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
            position_type: ConcentratedAmmPoolLiquidityPositions,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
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
            position_type: ConcentratedAmmPoolLiquidityPositions,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
            points: Some("10000000000000000000".parse::<U256>().unwrap()),
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [
                // simulate a position creation at second 0 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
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
            position_type: ConcentratedAmmPoolLiquidityPositions,
            update_type: ConcentratedAmmPoolUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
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
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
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
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(0.5),
                rewards_distributions: {
                    length: 3,
                    matches: [
                        {
                            account: Address::ZERO,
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
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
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
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(0.5),
                rewards_distributions: {
                    length: 3,
                    matches: [
                        {
                            account: Address::ZERO,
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound(
    ) {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(-0.5),
                rewards_distributions: {
                    length: 1,
                    matches: [
                        {
                            account: Address::ZERO,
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound(
    ) {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound(
    ) {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound(
    ) {
        let reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_no_measurements_multiple_rewards(
    ) {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_multiple_rewards(
    ) {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(0.5),
                rewards_distributions: {
                    length: 6,
                    matches: [
                        {
                            account: Address::ZERO,
                            token_address: first_reward_token,
                            amount: "5000000000000000000".parse().unwrap()
                        },
                        {
                            account: Address::ZERO,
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
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements_multiple_rewards(
    ) {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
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
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements_multiple_review(
    ) {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: -1,
                        upper_tick: 1,
                        alm_strategy_id: None,
                    },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(0.5),
                rewards_distributions: {
                    length: 6,
                    matches: [
                        {
                            account: Address::ZERO,
                            token_address: first_reward_token,
                            amount: "2500000000000000000".parse().unwrap()
                        },
                        {
                            account: Address::ZERO,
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound_multiple_rewards(
    ) {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            alm_strategy_id: None,
                        },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            alm_strategy_id: None,
                        },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(-0.5),
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: Address::ZERO,
                            token_address: first_reward_token,
                            amount: "10000000000000000000".parse().unwrap()
                        },
                        {
                            account: Address::ZERO,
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound_multiple_rewards(
    ) {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            alm_strategy_id: None,
                        },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            alm_strategy_id: None,
                        },
                }
            ],
            assertions: {
                kpi_measurement_percentage: Some(0.0),
                rewards_distributions: {
                    length: 2,
                    matches: [
                        {
                            account: Address::ZERO,
                            token_address: first_reward_token,
                            amount: "10000000000000000000".parse().unwrap()
                        },
                        {
                            account: Address::ZERO,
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound_multiple_rewards(
    ) {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            alm_strategy_id: None,
                        },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            alm_strategy_id: None,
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound_multiple_rewards(
    ) {
        let first_reward_token = Address::random();
        let second_reward_token = Address::random();

        let first_owner = Address::random();
        let second_owner = Address::random();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            alm_strategy_positions: [],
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
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            alm_strategy_id: None,
                        },
                },
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: -1,
                            upper_tick: 1,
                            alm_strategy_id: None,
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
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [
                // this one should have full weight as the range matches with
                // the incentivized subrange
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -1,
                    upper_tick: 1,
                    alm_strategy_id: None,
                },
                // this one should have reduced weight due to the wide range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -10,
                    upper_tick: 10,
                    alm_strategy_id: None,
                }
            ],
            alm_strategy_positions: [],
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
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [
                // this position is only 50% into the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -25,
                    upper_tick: 25,
                    alm_strategy_id: None,
                },
                // this position is only 75% into the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 25,
                    upper_tick: 125,
                    alm_strategy_id: None,
                }
            ],
            alm_strategy_positions: [],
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
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [
                // this position is only 50% into the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -25,
                    upper_tick: 25,
                    alm_strategy_id: None,
                },
                // this position is only 75% into the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 25,
                    upper_tick: 125,
                    alm_strategy_id: None,
                }
            ],
            alm_strategy_positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [
                // simulate a full liq removal at second 5 for the second position
                Update {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event:
                        ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: Bytes::from_static(&[1u8]),
                            owner: second_owner,
                            delta: "-5000000000000000000".parse().unwrap(),
                            lower_tick: 25,
                            upper_tick: 125,
                            alm_strategy_id: None,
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
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [
                // this position is entirely below the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -25,
                    upper_tick: -10,
                    alm_strategy_id: None,
                },
                // this position is entirely above the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 125,
                    upper_tick: 150,
                    alm_strategy_id: None,
                }
            ],
            alm_strategy_positions: [],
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
                            account: Address::ZERO,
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
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [
                // these positions are both fully contained in the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 25,
                    upper_tick: 50,
                    alm_strategy_id: None,
                },
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 0,
                    upper_tick: 100,
                    alm_strategy_id: None,
                }
            ],
            alm_strategy_positions: [],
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
        let alm_strategy_id = Bytes::from_static(&[0u8, 1u8, 2u8, 3u8]);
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
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -100,
                    upper_tick: 100,
                    alm_strategy_id: None,
                },
                // The ALM strategy's underlying position
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -1000,
                    upper_tick: 2000,
                    alm_strategy_id: Some(alm_strategy_id.clone())
                }
            ],
            alm_strategy_positions: [
                AlmStrategyPosition {
                    owner: second_owner,
                    liquidity: "800000".parse().unwrap(),
                    strategy_id: alm_strategy_id.clone()
                },
                AlmStrategyPosition {
                    owner: third_owner,
                    liquidity: "200000".parse().unwrap(),
                    strategy_id: alm_strategy_id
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
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 0,
                    upper_tick: 0,
                    alm_strategy_id: None,
                }
            ],
            alm_strategy_positions: [],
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
    async fn test_success_single_reward_position_on_one_tick_with_token0_weighting() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    weighting: Some(Weighting {
                        token0: U32_1_000_000,
                        token1: 0,
                        liquidity: 0
                    })
                }),
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some(50)
                }
            },
            positions: [
                // This position should only have token 0 as it's entirely above the current pool's tick
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 70,
                    upper_tick: 80,
                    alm_strategy_id: None
                },
                // This position should only have token 1 instead as it's entirely below the current pool's tick
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 10,
                    upper_tick: 20,
                    alm_strategy_id: None
                }
            ],
            alm_strategy_positions: [],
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
    async fn test_success_single_reward_position_on_one_tick_with_token1_weighting() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        test_concentrated_liquidity_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPositions,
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
                    weighting: Some(Weighting {
                        token0: 0,
                        token1: U32_1_000_000,
                        liquidity: 0
                    })
                }),
                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some(50)
                }
            },
            positions: [
                // This position should only have token 0 as it's entirely above the current pool's tick
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 70,
                    upper_tick: 80,
                    alm_strategy_id: None,
                },
                // This position should only have token 1 instead as it's entirely below the current pool's tick
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 10,
                    upper_tick: 20,
                    alm_strategy_id: None,
                }
            ],
            alm_strategy_positions: [],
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
                            account: second_owner,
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
