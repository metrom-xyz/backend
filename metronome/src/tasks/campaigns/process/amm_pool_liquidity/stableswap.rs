use std::{collections::hash_map::Entry, convert::Infallible};

use alloy::primitives::{Address, BigIntConversionError, Bytes, I256, U256};
use thiserror::Error;
use tracing::Instrument;

use crate::{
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
        updates::{AmmPoolUpdate, AmmPoolUpdatePayload, StableSwapAmmPoolUpdatePayload},
    },
};

#[derive(Debug)]
pub struct StableSwapAmmPoolLiquidityPosition {
    pub id: Bytes,
    pub owner: Address,
    pub liquidity: U256,
}

impl From<StableSwapAmmPoolLiquidityPosition> for AmmPoolLiquidityPosition {
    fn from(value: StableSwapAmmPoolLiquidityPosition) -> Self {
        AmmPoolLiquidityPosition {
            id: value.id,
            owner: value.owner,
            liquidity: value.liquidity,
            direct: None,
            lower_tick: None,
            upper_tick: None,
        }
    }
}

impl DistributablePosition<ProcessableAmmPool> for StableSwapAmmPoolLiquidityPosition {
    type Id = Address;

    fn id(&self) -> Self::Id {
        self.owner
    }

    fn owner(&self) -> Address {
        self.owner
    }

    fn active_weight(
        &self,
        _campaign: &ProcessableTargetedCampaign<ProcessableAmmPool>,
    ) -> Result<U256, Box<dyn std::error::Error + Send + Sync>> {
        Ok(self.liquidity)
    }
}

impl From<AmmPoolLiquidityPosition> for StableSwapAmmPoolLiquidityPosition {
    fn from(value: AmmPoolLiquidityPosition) -> Self {
        Self {
            id: value.id,
            owner: value.owner,
            liquidity: value.liquidity,
        }
    }
}

#[derive(Error, Debug)]
pub enum ProcessUpdateError {
    #[error("Could not distribute rewards")]
    Distribute(#[source] DistributeError<ProcessableAmmPool, StableSwapAmmPoolLiquidityPosition>),
    #[error("Invalid delta {0}")]
    InvalidDelta(I256, #[source] BigIntConversionError),
    #[error("Tried to burn from non existing position")]
    NegativeBurn(#[source] BigIntConversionError),
    #[error("Tried to burn more than allowed on position")]
    BurnMoreThanAllowed,
    #[error("Concentrated pool update passed to full range liquidity updates processor")]
    ConcentratedPoolUpdate,
    #[error("No source position owned by {0} while processing a liquidity transfer event")]
    NoSourcePosition(Address),
}

pub struct StableSwapLiquidityUpdatesProcessor {
    distributor: Distributor<ProcessableAmmPool, StableSwapAmmPoolLiquidityPosition>,
}

impl StableSwapLiquidityUpdatesProcessor {
    pub async fn new(
        campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
        distribution_period: DistributionPeriod,
        positions: Vec<AmmPoolLiquidityPosition>,
        staking_contracts: Vec<Address>,
        processed_kpi: ProcessedKpi,
    ) -> Result<Self, Infallible> {
        Ok(Self {
            distributor: Distributor::new(
                campaign,
                distribution_period,
                positions
                    .into_iter()
                    .map(|position| position.into())
                    .collect(),
                staking_contracts,
                processed_kpi,
            )
            .in_current_span()
            .await,
        })
    }
}

impl UpdatesProcessor<ProcessableAmmPool, AmmPoolLiquidityPosition, AmmPoolUpdate>
    for StableSwapLiquidityUpdatesProcessor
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
            AmmPoolUpdatePayload::Concentrated(_) => {
                Err(ProcessUpdateError::ConcentratedPoolUpdate)?
            }
            AmmPoolUpdatePayload::StableSwap(StableSwapAmmPoolUpdatePayload::Liquidity {
                owner,
                delta,
            }) => match self.distributor.position(owner) {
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

                    entry.insert(StableSwapAmmPoolLiquidityPosition {
                        id: owner.0.into(),
                        owner,
                        liquidity: resolved_delta,
                    });
                }
            },
            AmmPoolUpdatePayload::StableSwap(StableSwapAmmPoolUpdatePayload::Transfer {
                from,
                to,
                amount,
            }) => {
                if staking_contracts.contains(&to) || staking_contracts.contains(&from) {
                    return Ok(());
                }

                match self.distributor.position(from) {
                    Entry::Vacant(_) => Err(ProcessUpdateError::NoSourcePosition(from))?,
                    Entry::Occupied(entry) => {
                        entry.into_mut().liquidity -= amount;
                    }
                }

                let pool_address = self.distributor.campaign().target.address;
                self.distributor
                    .position(to)
                    .or_insert_with(|| {
                        let pool_address: Bytes = pool_address.0.into();
                        let to_bytes: Bytes = to.0.into();
                        StableSwapAmmPoolLiquidityPosition {
                            // replicate the subgraph's id structure
                            id: [pool_address, to_bytes].concat().into(),
                            owner: to,
                            liquidity: U256::ZERO,
                        }
                    })
                    .liquidity += amount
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
    use std::{cmp::Ordering, sync::Arc};

    use alloy::primitives::B256;
    use chrono::{DateTime, NaiveDateTime};
    use metrom_commons::types::{
        amm::Amm,
        specification::{KpiGoal, KpiSpecification, Specification},
    };

    #[mockall_double::double]
    use crate::db::Db;
    use crate::{
        tasks::campaigns::process::{
            amm_pool_liquidity::process_kpi, distribution_period::process_distribution_period,
        },
        test_updates_processor_scenario,
        types::campaigns::{Distributions, ProcessableDistributables, Reward},
    };

    use super::*;

    async fn mock_average_tvl(
        db: &mut Db,
        chain_id: i32,
        pool_address: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
        tvl: Option<f64>,
    ) {
        db.expect_get_average_amm_pool_tvl_in_range()
            .times(1)
            .withf(move |arg_chain_id, arg_pool_address, arg_from, arg_to| {
                assert_eq!(*arg_chain_id, chain_id);
                assert_eq!(*arg_pool_address, pool_address);
                assert_eq!(*arg_from, from);
                assert_eq!(*arg_to, to);
                true
            })
            .return_once(move |_, _, _, _| Ok(tvl));
    }

    #[tokio::test]
    async fn test_success_no_liquidity() {
        let reward_token = Address::random();
        let owner = Address::random();

        test_updates_processor_scenario!({
            processor_type: StableSwapLiquidityUpdatesProcessor,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                staking_contracts: vec![],
                pool: {
                    amm: Amm::StableSwap,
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
                // simulate a position creation at second 5 with 5 liquidity units
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner,
                            delta: "5000000000000000000".parse().unwrap(),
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
                            account: Address::ZERO,
                            token_address: reward_token,
                            amount: "5000000000000000000".parse().unwrap()
                        },
                        {
                            account: owner,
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
    async fn test_success_no_liquidity_points() {
        let db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: Address::random(),
                tick: Some("0".parse().unwrap()),
            },
            // 1 point
            distributables: ProcessableDistributables::Points(
                "10000000000000000000".parse().unwrap(),
            ),
            updated_at: Some(from),
            specification: None,
        };

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            1,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let assignments = match assignments {
            Distributions::Points(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 1);
        assert!(kpi_measurement.is_none());

        let assignment = assignments.first().unwrap();
        assert_eq!(assignment.account, owner);
        assert_eq!(assignment.amount, "5000000000000000000".parse().unwrap());
    }

    #[tokio::test]
    async fn test_success_multiple() {
        let db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
            specification: None,
        };

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            chain_id,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 2);
        assert!(kpi_measurement.is_none());

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));

        let first_reward_assignment = reward_assignments.first().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments.last().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token.clone());
        assert_eq!(
            second_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_points() {
        let db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            // 1 point
            distributables: ProcessableDistributables::Points(
                "10000000000000000000".parse().unwrap(),
            ),
            updated_at: Some(from),
            specification: None,
        };

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            chain_id,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut assignments = match assignments {
            Distributions::Points(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(assignments.len(), 2);
        assert!(kpi_measurement.is_none());

        assignments.sort_by(|a, b| a.account.cmp(&b.account));

        let first_reward_assignment = assignments.first().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = assignments.last().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(
            second_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_multiple_rewards() {
        let db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
            specification: None,
        };

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            chain_id,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 4);
        assert!(kpi_measurement.is_none());

        reward_assignments.sort_by(|a, b| {
            let by_account = a.account.cmp(&b.account);
            if by_account == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                by_account
            }
        });

        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "1500000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "500000".parse().unwrap());
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_no_measurements() {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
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
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, None).await;

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            1,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });

        assert_eq!(reward_assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements() {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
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
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            1,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 3);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "5000000000000000000".parse().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "3750000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "1250000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements() {
        let mut db = Db::default();
        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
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
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, None).await;

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            1,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements() {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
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
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            1,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 3);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "5625000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "1875000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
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
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            1,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 1);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, -0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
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
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(100.0)).await;

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            1,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 1);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 0.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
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
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(200.0)).await;

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            1,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;
        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));

        assert_eq!(reward_assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        let first_reward_assignment = reward_assignments.first().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments.last().unwrap();
        assert_eq!(second_reward_assignment.account, second_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token);
        assert_eq!(
            second_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_amount = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_token = Address::random();
        let reward = Reward {
            token_address: reward_token,
            amount: reward_amount,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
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
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(250.0)).await;

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            1,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;
        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));

        assert_eq!(reward_assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        let first_reward_assignment = reward_assignments.first().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 1.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_no_measurements_multiple_rewards(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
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
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, None).await;

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            1,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 4);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "1500000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "500000".parse().unwrap());

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_multiple_rewards(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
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
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            1,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 6);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let recoverable_reward_assignment_1 = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment_1.account, Address::ZERO);
        assert_eq!(
            recoverable_reward_assignment_1.token_address,
            reward_token_1
        );
        assert_eq!(
            recoverable_reward_assignment_1.amount,
            "5000000000000000000".parse().unwrap()
        );

        let recoverable_reward_assignment_2 = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment_2.account, Address::ZERO);
        assert_eq!(
            recoverable_reward_assignment_2.token_address,
            reward_token_2
        );
        assert_eq!(
            recoverable_reward_assignment_2.amount,
            "1000000".parse().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "3750000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "750000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "1250000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "250000".parse().unwrap());

        assert_eq!(kpi_measurement.unwrap().percentage, 0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements_multiple_rewards(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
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
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, None).await;

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            1,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 4);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "1500000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "500000".parse().unwrap());

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements_multiple_review(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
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
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            1,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 6);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(
            first_recoverable_reward_assignment.token_address,
            reward_token_1
        );
        assert_eq!(
            first_recoverable_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let second_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(
            second_recoverable_reward_assignment.token_address,
            reward_token_2
        );
        assert_eq!(
            second_recoverable_reward_assignment.amount,
            "500000".parse().unwrap()
        );

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "5625000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "1125000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "1875000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "375000".parse().unwrap());

        assert_eq!(kpi_measurement.unwrap().percentage, 0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound_multiple_rewards(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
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
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            1,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });
        assert_eq!(reward_assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(
            first_recoverable_reward_assignment.token_address,
            reward_token_1
        );
        assert_eq!(
            first_recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );

        let second_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(
            second_recoverable_reward_assignment.token_address,
            reward_token_2
        );
        assert_eq!(
            second_recoverable_reward_assignment.amount,
            "2000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, -0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound_multiple_rewards(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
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
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(100.0)).await;

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            1,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 2);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(
            first_recoverable_reward_assignment.token_address,
            reward_token_1
        );
        assert_eq!(
            first_recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );

        let second_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_recoverable_reward_assignment.account, Address::ZERO);
        assert_eq!(
            second_recoverable_reward_assignment.token_address,
            reward_token_2
        );
        assert_eq!(
            second_recoverable_reward_assignment.amount,
            "2000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 0.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound_multiple_rewards(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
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
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(200.0)).await;

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            1,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 4);
        assert!(kpi_measurement.is_some());

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });
        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "1500000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "500000".parse().unwrap());

        assert_eq!(kpi_measurement.unwrap().percentage, 1.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound_multiple_rewards(
    ) {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_address = Address::random();

        let reward_token_1 = "0x1000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_1 = "10000000000000000000".parse().unwrap(); // 1 ether
        let reward_1 = Reward {
            token_address: reward_token_1,
            amount: reward_amount_1,
        };

        let reward_token_2 = "0x2000000000000000000000000000000000000000"
            .parse::<Address>()
            .unwrap();
        let reward_amount_2 = "2000000".parse().unwrap(); // 1 ether
        let reward_2 = Reward {
            token_address: reward_token_2,
            amount: reward_amount_2,
        };

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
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
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(250.0)).await;

        let distribution_period = process_distribution_period(&campaign, campaign.to).unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            1,
            campaign.target.address,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                vec![],
                vec![],
                processed_kpi,
            )
            .await
            .unwrap(),
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                AmmPoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: AmmPoolUpdatePayload::StableSwap(
                        StableSwapAmmPoolUpdatePayload::Liquidity {
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            Distributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        reward_assignments.sort_by(|a, b| {
            let ordering = a.account.cmp(&b.account);
            if ordering == Ordering::Equal {
                a.token_address.cmp(&b.token_address)
            } else {
                ordering
            }
        });

        assert_eq!(reward_assignments.len(), 4);
        assert!(kpi_measurement.is_some());

        let mut reward_assignments_iter = reward_assignments.into_iter();

        let first_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(first_reward_assignment.account, first_owner);
        assert_eq!(first_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            first_reward_assignment.amount,
            "7500000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(second_reward_assignment.account, first_owner);
        assert_eq!(second_reward_assignment.token_address, reward_token_2);
        assert_eq!(second_reward_assignment.amount, "1500000".parse().unwrap());

        let third_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(third_reward_assignment.account, second_owner);
        assert_eq!(third_reward_assignment.token_address, reward_token_1);
        assert_eq!(
            third_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let fourth_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(fourth_reward_assignment.account, second_owner);
        assert_eq!(fourth_reward_assignment.token_address, reward_token_2);
        assert_eq!(fourth_reward_assignment.amount, "500000".parse().unwrap());

        assert_eq!(kpi_measurement.unwrap().percentage, 1.5);
    }
}
