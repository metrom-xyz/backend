use std::collections::hash_map::Entry;

use alloy::primitives::{Address, BigIntConversionError, Bytes, B256, I256, U256};
use thiserror::Error;
use tracing::Instrument;

use crate::{
    constants::ONE_MILLION,
    tasks::campaigns::process::{
        distribution_period::DistributionPeriod,
        distributor::{
            DistributablePosition, DistributeError, Distributor, FinalizedDistributionsBundle,
            ProcessedKpi,
        },
        updates_processor::UpdatesProcessor,
    },
    types::{
        campaigns::{ProcessableAmmPool, ProcessableTargetedCampaign},
        positions::AmmPoolLiquidityPosition,
        updates::{AmmPoolUpdate, AmmPoolUpdatePayload, ConcentratedAmmPoolUpdatePayload},
    },
};

fn process_incentivized_tick_range(
    campaign: &ProcessableTargetedCampaign<ProcessableAmmPool>,
) -> Result<Option<(I256, I256)>, BigIntConversionError> {
    let range = if let Some(price_range) = campaign
        .specification
        .as_ref()
        .and_then(|specification| specification.price_range.as_ref())
    {
        Some((price_range.from.try_into()?, price_range.to.try_into()?))
    } else {
        None
    };

    Ok(range)
}

#[derive(Error, Debug)]
pub enum ActiveLiquidityError {
    #[error("No tick present in the pool targeted by campaign with id {0}")]
    NoTick(B256),
    #[error("Could not process incentivized tick range")]
    ProcessIncentivizedTickRange(#[source] BigIntConversionError),
    #[error("Could not compute intersecting tick range ({0} -> {1})")]
    ComputeIntersectingTickRange(I256, I256, #[source] BigIntConversionError),
    #[error("Could not compute full tick range ({0} -> {1})")]
    ComputeFullTickRange(I256, I256, #[source] BigIntConversionError),
}

#[derive(Debug)]
pub struct ConcentratedPosition {
    pub id: Bytes,
    pub owner: Address,
    pub liquidity: U256,
    pub direct: bool,
    pub lower_tick: I256,
    pub upper_tick: I256,
}

impl From<ConcentratedPosition> for AmmPoolLiquidityPosition {
    fn from(value: ConcentratedPosition) -> Self {
        AmmPoolLiquidityPosition {
            id: value.id,
            owner: value.owner,
            liquidity: value.liquidity,
            direct: Some(value.direct),
            lower_tick: Some(value.lower_tick),
            upper_tick: Some(value.upper_tick),
        }
    }
}

impl DistributablePosition<ProcessableAmmPool> for ConcentratedPosition {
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
    ) -> Result<U256, Box<dyn std::error::Error + Send + Sync>> {
        let current_tick = campaign
            .target
            .tick
            .ok_or(ActiveLiquidityError::NoTick(campaign.id))?;

        let multiplier = if let Some((range_from, range_to)) =
            process_incentivized_tick_range(campaign)
                .map_err(ActiveLiquidityError::ProcessIncentivizedTickRange)?
        {
            let lower_bound = range_from.max(self.lower_tick);
            let upper_bound = range_to.min(self.upper_tick);

            if self.lower_tick >= range_from && self.upper_tick <= range_to {
                // the position is fully in the incentivized range, return its full weight
                ONE_MILLION
            } else if self.upper_tick <= range_from
                || self.lower_tick >= range_to
                || lower_bound > upper_bound
            {
                // the position is completely outside the incentivized range, nullify it
                U256::ZERO
            } else {
                // the position is only partially in the incentivized range, its weight multiplier will have
                // to be < 1, and its weight reduced
                let intersecting_range: U256 =
                    (upper_bound - lower_bound).try_into().map_err(|err| {
                        ActiveLiquidityError::ComputeIntersectingTickRange(
                            lower_bound,
                            upper_bound,
                            err,
                        )
                    })?;

                let full_range: U256 =
                    (self.upper_tick - self.lower_tick)
                        .try_into()
                        .map_err(|err| {
                            ActiveLiquidityError::ComputeFullTickRange(
                                self.lower_tick,
                                self.upper_tick,
                                err,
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

#[derive(Error, Debug)]
pub enum ConcentratedPositionFromPositionError {
    #[error("Missing direct attribute")]
    Direct,
    #[error("Missing lower tick attribute")]
    LowerTick,
    #[error("Missing upper tick attribute")]
    UpperTick,
}

impl TryFrom<AmmPoolLiquidityPosition> for ConcentratedPosition {
    type Error = ConcentratedPositionFromPositionError;

    fn try_from(value: AmmPoolLiquidityPosition) -> Result<Self, Self::Error> {
        Ok(Self {
            id: value.id,
            owner: value.owner,
            liquidity: value.liquidity,
            direct: value
                .direct
                .ok_or(ConcentratedPositionFromPositionError::Direct)?,
            lower_tick: value
                .lower_tick
                .ok_or(ConcentratedPositionFromPositionError::LowerTick)?,
            upper_tick: value
                .upper_tick
                .ok_or(ConcentratedPositionFromPositionError::UpperTick)?,
        })
    }
}

#[derive(Error, Debug)]
pub enum ProcessUpdateError {
    #[error("Could not distribute rewards")]
    Distribute(#[source] DistributeError<ProcessableAmmPool, ConcentratedPosition>),
    #[error("Invalid delta {0}")]
    InvalidDelta(I256, #[source] BigIntConversionError),
    #[error("Tried to burn from non existing position")]
    NegativeBurn(#[source] BigIntConversionError),
    #[error("Tried to burn more than allowed on position")]
    BurnMoreThanAllowed,
    #[error("Full range pool update passed to concentrated liquidity updates processor")]
    StableSwapPoolUpdate,
}

pub struct ConcentratedLiquidityUpdatesProcessor {
    distributor: Distributor<ProcessableAmmPool, ConcentratedPosition>,
}

impl ConcentratedLiquidityUpdatesProcessor {
    pub async fn new(
        campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
        distribution_period: DistributionPeriod,
        positions: Vec<AmmPoolLiquidityPosition>,
        staking_contracts: Vec<Address>,
        processed_kpi: ProcessedKpi,
    ) -> Result<Self, ConcentratedPositionFromPositionError> {
        let mut converted_positions = vec![];
        for position in positions.into_iter() {
            converted_positions.push(position.try_into()?);
        }

        Ok(Self {
            distributor: Distributor::new(
                campaign,
                distribution_period,
                converted_positions,
                staking_contracts,
                processed_kpi,
            )
            .in_current_span()
            .await,
        })
    }
}

impl UpdatesProcessor<ProcessableAmmPool, AmmPoolLiquidityPosition, AmmPoolUpdate>
    for ConcentratedLiquidityUpdatesProcessor
{
    fn process_update(
        &mut self,
        update: AmmPoolUpdate,
        staking_contracts: &[Address],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.distributor
            .distribute(update.timestamp)
            .map_err(ProcessUpdateError::Distribute)?;

        match update.payload {
            AmmPoolUpdatePayload::StableSwap(_) => Err(ProcessUpdateError::StableSwapPoolUpdate)?,
            AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                position_id,
                owner,
                lower_tick,
                upper_tick,
                direct,
                delta,
            }) => match self.distributor.position(position_id.clone()) {
                Entry::Occupied(mut entry) => {
                    let position = entry.get_mut();
                    let absolute_delta: U256 = delta
                        .abs()
                        .try_into()
                        .map_err(|err| ProcessUpdateError::InvalidDelta(delta, err))?;
                    if delta.is_negative() {
                        position.liquidity = position
                            .liquidity
                            .checked_sub(absolute_delta)
                            .ok_or(ProcessUpdateError::BurnMoreThanAllowed)?;
                    } else {
                        position.liquidity += absolute_delta;
                    }
                }
                Entry::Vacant(entry) => {
                    let resolved_delta: U256 =
                        delta.try_into().map_err(ProcessUpdateError::NegativeBurn)?;

                    entry.insert(ConcentratedPosition {
                        id: position_id,
                        owner,
                        liquidity: resolved_delta,
                        direct,
                        lower_tick,
                        upper_tick,
                    });
                }
            },
            AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Transfer {
                position_id,
                to,
            }) => {
                // if the following statement is true is a staking operation. Ignore it so that the liquidity
                // is still owned by the staker in our system
                if !staking_contracts.contains(&to) {
                    // here we don't throw if we don't find the position as it might have been blacklisted
                    // for example
                    if let Entry::Occupied(entry) = self.distributor.position(position_id) {
                        entry.into_mut().owner = to;
                    }
                }
            }
            AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Tick(
                new_tick,
            )) => {
                self.distributor.campaign().target.tick = Some(new_tick);
            }
        };

        Ok(())
    }

    fn finalize(
        self: Box<Self>,
    ) -> Result<
        FinalizedDistributionsBundle<ProcessableAmmPool, AmmPoolLiquidityPosition>,
        Box<dyn std::error::Error + Send + Sync>,
    > {
        let finalized_bundle = self.distributor.finalize()?;

        Ok(FinalizedDistributionsBundle {
            campaign: finalized_bundle.campaign,
            distributions: finalized_bundle.distributions,
            kpi_measurement: finalized_bundle.kpi_measurement,
            positions: finalized_bundle
                .positions
                .into_iter()
                .map(|position| position.into())
                .collect(),
        })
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
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: Bytes::new(),
                        owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false
                    })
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
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [],
            points: Some("10000000000000000000".parse::<U256>().unwrap()),
            rewards: [],
            mocked_average_tvl: None,
            updates: [
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: Bytes::new(),
                        owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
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
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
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
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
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
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: Bytes::new(),
                        owner: first_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(ConcentratedAmmPoolUpdatePayload::Liquidity {
                        position_id: "0x02".parse().unwrap(),
                        owner: second_owner,
                        delta: "5000000000000000000".parse().unwrap(),
                        lower_tick: I256::MINUS_ONE,
                        upper_tick: I256::ONE,
                        direct: false,
                    }),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(
                        ConcentratedAmmPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(
                        ConcentratedAmmPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(
                        ConcentratedAmmPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(
                        ConcentratedAmmPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(
                        ConcentratedAmmPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(
                        ConcentratedAmmPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(
                        ConcentratedAmmPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(
                        ConcentratedAmmPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(
                        ConcentratedAmmPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(
                        ConcentratedAmmPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [
                // this one should have full weight as the range matches with
                // the incentivized subrange
                AmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: Some(I256::MINUS_ONE),
                    upper_tick: Some(I256::ONE),
                    direct: Some(false),
                },
                // this one should have reduced weight due to the wide range
                AmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: Some(<i32 as TryInto<I256>>::try_into(-10i32).unwrap()),
                    upper_tick: Some(<i32 as TryInto<I256>>::try_into(10i32).unwrap()),
                    direct: Some(false),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [
                // this position is only 50% into the range
                AmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: Some(<i32 as TryInto<I256>>::try_into(-25i32).unwrap()),
                    upper_tick: Some(<i32 as TryInto<I256>>::try_into(25i32).unwrap()),
                    direct: Some(false),
                },
                // this position is only 75% into the range
                AmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: Some(<i32 as TryInto<I256>>::try_into(25i32).unwrap()),
                    upper_tick: Some(<i32 as TryInto<I256>>::try_into(125i32).unwrap()),
                    direct: Some(false),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [
                // this position is only 50% into the range
                AmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: Some(<i32 as TryInto<I256>>::try_into(-25i32).unwrap()),
                    upper_tick: Some(<i32 as TryInto<I256>>::try_into(25i32).unwrap()),
                    direct: Some(false),
                },
                // this position is only 75% into the range
                AmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: Some(<i32 as TryInto<I256>>::try_into(25i32).unwrap()),
                    upper_tick: Some(<i32 as TryInto<I256>>::try_into(125i32).unwrap()),
                    direct: Some(false),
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
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::Concentrated(
                        ConcentratedAmmPoolUpdatePayload::Liquidity {
                            position_id: Bytes::from_static(&[1u8]),
                            owner: second_owner,
                            delta: "-5000000000000000000".parse().unwrap(),
                            lower_tick: <i32 as TryInto<I256>>::try_into(25i32).unwrap(),
                            upper_tick: <i32 as TryInto<I256>>::try_into(125i32).unwrap(),
                            direct: false,
                        }
                    ),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [
                // this position is entirely below the range
                AmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: Some(<i32 as TryInto<I256>>::try_into(-25i32).unwrap()),
                    upper_tick: Some(<i32 as TryInto<I256>>::try_into(-10i32).unwrap()),
                    direct: Some(false),
                },
                // this position is entirely above the range
                AmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: Some(<i32 as TryInto<I256>>::try_into(125i32).unwrap()),
                    upper_tick: Some(<i32 as TryInto<I256>>::try_into(150i32).unwrap()),
                    direct: Some(false),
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
                staking_contracts: vec![],
                pool: {
                    amm: Amm::ConcentratedLiquidityV3,
                    tick: Some("0".parse().unwrap())
                }
            },
            positions: [
                // these positions are both fully contained in the range
                AmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[0u8]),
                    owner: first_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: Some(<i32 as TryInto<I256>>::try_into(25i32).unwrap()),
                    upper_tick: Some(<i32 as TryInto<I256>>::try_into(50i32).unwrap()),
                    direct: Some(false),
                },
                AmmPoolLiquidityPosition {
                    id: Bytes::from_static(&[1u8]),
                    owner: second_owner,
                    liquidity: "5000000000000000000".parse().unwrap(),
                    lower_tick: Some(<i32 as TryInto<I256>>::try_into(0i32).unwrap()),
                    upper_tick: Some(<i32 as TryInto<I256>>::try_into(100i32).unwrap()),
                    direct: Some(false),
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
}
