use std::collections::hash_map::Entry;

use alloy::primitives::{Address, Bytes, U256};
use anyhow::Context;
use metrom_commons::{
    types::{
        positions::ConcentratedAmmPoolLiquidityPosition,
        updates::{CarbonAmmPoolUpdateEvent, ConcentratedAmmPoolUpdateEvent, Update},
    },
    utils::encode_carbon_order_id,
};
use tracing::Instrument;

use crate::{
    constants::ONE_MILLION,
    tasks::campaigns::process::{
        distribution_period::DistributionPeriod,
        distributor::{
            DistributablePosition, Distributor, FinalizedDistributionsBundle, ProcessedKpi,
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

        let multiplier = if let Some(price_range) = campaign
            .specification
            .as_ref()
            .and_then(|specification| specification.price_range.as_ref())
        {
            let lower_bound = price_range.from.max(self.lower_tick);
            let upper_bound = price_range.to.min(self.upper_tick);

            if self.lower_tick >= price_range.from && self.upper_tick <= price_range.to {
                // the position is fully in the incentivized range, return its full weight
                ONE_MILLION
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

                intersecting_range * ONE_MILLION / full_range
            }
        } else if self.lower_tick <= current_tick && self.upper_tick >= current_tick {
            ONE_MILLION
        } else {
            U256::ZERO
        };

        Ok(self.liquidity * multiplier / ONE_MILLION)
    }
}

pub struct ConcentratedLiquidityUpdatesProcessor(
    Distributor<ProcessableAmmPool, ConcentratedAmmPoolLiquidityPosition>,
);

impl ConcentratedLiquidityUpdatesProcessor {
    pub async fn new(
        campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
        distribution_period: DistributionPeriod,
        positions: Vec<ConcentratedAmmPoolLiquidityPosition>,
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
        ConcentratedAmmPoolLiquidityPosition,
        ConcentratedAmmPoolUpdateEvent,
    > for ConcentratedLiquidityUpdatesProcessor
{
    fn process_update(
        &mut self,
        update: Update<ConcentratedAmmPoolUpdateEvent>,
    ) -> anyhow::Result<()> {
        self.0.distribute(update.timestamp)?;

        match update.event {
            ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                position_id,
                owner,
                lower_tick,
                upper_tick,
                direct,
                delta,
            } => match self.0.position(position_id.clone()) {
                Entry::Occupied(mut entry) => {
                    let position = entry.get_mut();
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
                Entry::Vacant(entry) => {
                    let resolved_delta: U256 = delta
                        .try_into()
                        .context("Negative delta for new position")?;

                    entry.insert(ConcentratedAmmPoolLiquidityPosition {
                        id: position_id,
                        owner,
                        liquidity: resolved_delta,
                        direct,
                        lower_tick,
                        upper_tick,
                    });
                }
            },
            ConcentratedAmmPoolUpdateEvent::LiquidityTransfer { position_id, to } => {
                // here we don't throw if we don't find the position as it might have been blacklisted
                // for example
                if let Entry::Occupied(entry) = self.0.position(position_id) {
                    entry.into_mut().owner = to;
                }
            }
            ConcentratedAmmPoolUpdateEvent::TickChange(new_tick) => {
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

        match update.event {
            CarbonAmmPoolUpdateEvent::StrategyChange {
                id,
                owner,
                order0,
                order1,
            } => {
                if let Some(order) = order0 {
                    let order_id = encode_carbon_order_id(id.clone(), 0);
                    match self.0.position(order_id.clone()) {
                        Entry::Occupied(mut entry) => {
                            let position = entry.get_mut();
                            position.owner = owner;
                            position.lower_tick = order.lower_tick;
                            position.upper_tick = order.upper_tick;
                            position.liquidity = order.liquidity;
                        }
                        Entry::Vacant(entry) => {
                            entry.insert(ConcentratedAmmPoolLiquidityPosition {
                                id: order_id,
                                owner,
                                direct: true,
                                lower_tick: order.lower_tick,
                                upper_tick: order.upper_tick,
                                liquidity: order.liquidity,
                            });
                        }
                    };
                }

                if let Some(order) = order1 {
                    let order_id = encode_carbon_order_id(id.clone(), 0);
                    match self.0.position(order_id.clone()) {
                        Entry::Occupied(mut entry) => {
                            let position = entry.get_mut();
                            position.owner = owner;
                            position.lower_tick = order.lower_tick;
                            position.upper_tick = order.upper_tick;
                            position.liquidity = order.liquidity;
                        }
                        Entry::Vacant(entry) => {
                            entry.insert(ConcentratedAmmPoolLiquidityPosition {
                                id: order_id,
                                owner,
                                direct: true,
                                lower_tick: order.lower_tick,
                                upper_tick: order.upper_tick,
                                liquidity: order.liquidity,
                            });
                        }
                    };
                }
            }
            CarbonAmmPoolUpdateEvent::StrategyTransfer { id, to } => {
                // here we don't throw if we don't find the orders as they might have been blacklisted
                // for example

                if let Entry::Occupied(entry) =
                    self.0.position(encode_carbon_order_id(id.clone(), 0))
                {
                    entry.into_mut().owner = to;
                }

                if let Entry::Occupied(entry) =
                    self.0.position(encode_carbon_order_id(id.clone(), 1))
                {
                    entry.into_mut().owner = to;
                }
            }
            CarbonAmmPoolUpdateEvent::StrategyDelete(id) => {
                // here we just set liquidity to zero for both the deleted strategy's orders

                if let Entry::Occupied(entry) =
                    self.0.position(encode_carbon_order_id(id.clone(), 0))
                {
                    entry.into_mut().liquidity = U256::ZERO;
                }

                if let Entry::Occupied(entry) =
                    self.0.position(encode_carbon_order_id(id.clone(), 1))
                {
                    entry.into_mut().liquidity = U256::ZERO;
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
        specification::{KpiGoal, KpiSpecification, PriceRange, Specification},
    };

    use crate::{
        tasks::campaigns::process::amm_pool_liquidity::process_kpi,
        test_updates_processor_scenario,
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

        test_updates_processor_scenario!({
                    processor_type: ConcentratedLiquidityUpdatesProcessor,
        position_type: ConcentratedAmmPoolLiquidityPosition,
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
                                direct: false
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

        test_updates_processor_scenario!({
                    processor_type: ConcentratedLiquidityUpdatesProcessor,
        position_type: ConcentratedAmmPoolLiquidityPosition,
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
                                direct: false,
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

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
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
                        direct: false,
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
                        direct: false,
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

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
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
                        direct: false,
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
                        direct: false,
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

        test_updates_processor_scenario!({
            processor_type: ConcentratedLiquidityUpdatesProcessor,
            position_type: ConcentratedAmmPoolLiquidityPosition,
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
                        direct: false,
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
                        direct: false,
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

        test_updates_processor_scenario!({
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
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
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
                        direct: false,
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
                        direct: false,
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

        test_updates_processor_scenario!({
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
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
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
                        direct: false,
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
                        direct: false,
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

        test_updates_processor_scenario!({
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
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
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
                        direct: false,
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
                        direct: false,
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

        test_updates_processor_scenario!({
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
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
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
                        direct: false,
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
                        direct: false,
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

        test_updates_processor_scenario!({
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
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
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
                        direct: false,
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
                        direct: false,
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

        test_updates_processor_scenario!({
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
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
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
                        direct: false,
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
                        direct: false,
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

        test_updates_processor_scenario!({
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
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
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
                        direct: false,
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
                        direct: false,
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

        test_updates_processor_scenario!({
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
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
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
                        direct: false,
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
                        direct: false,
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

        test_updates_processor_scenario!({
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
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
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
                        direct: false,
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
                        direct: false,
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

        test_updates_processor_scenario!({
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
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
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
                        direct: false,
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
                        direct: false,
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

        test_updates_processor_scenario!({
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
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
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
                        direct: false,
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
                        direct: false,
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

        test_updates_processor_scenario!({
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
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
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
                            direct: false,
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
                            direct: false,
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

        test_updates_processor_scenario!({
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
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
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
                            direct: false,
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
                            direct: false,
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

        test_updates_processor_scenario!({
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
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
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
                            direct: false,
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
                            direct: false,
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

        test_updates_processor_scenario!({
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
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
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
                            direct: false,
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
                            direct: false,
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

        test_updates_processor_scenario!({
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
                }),

                pool: {
                    amm: Amm::UniswapV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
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
                            direct: false,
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
                            direct: false,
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

        test_updates_processor_scenario!({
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
                    })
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
                    direct: false,
                },
                // this one should have reduced weight due to the wide range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: -10,
                    upper_tick: 10,
                    direct: false,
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

        test_updates_processor_scenario!({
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
                    })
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
                    direct: false,
                },
                // this position is only 75% into the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 25,
                    upper_tick: 125,
                    direct: false,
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

        test_updates_processor_scenario!({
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
                    })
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
                    direct: false,
                },
                // this position is only 75% into the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 25,
                    upper_tick: 125,
                    direct: false,
                }
            ],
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
                            direct: false,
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

        test_updates_processor_scenario!({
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
                    })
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
                    direct: false,
                },
                // this position is entirely above the range
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 125,
                    upper_tick: 150,
                    direct: false,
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

        test_updates_processor_scenario!({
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
                    })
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
                    direct: false,
                },
                ConcentratedAmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: 0,
                    upper_tick: 100,
                    direct: false,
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
    async fn test_success_single_reward_position_on_one_tick() {
        let reward_token = Address::random();
        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        test_updates_processor_scenario!({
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
                    })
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
                    direct: false,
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
