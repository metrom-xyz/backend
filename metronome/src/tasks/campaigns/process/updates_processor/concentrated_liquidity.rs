use std::{collections::hash_map::Entry, sync::Arc};

use alloy::primitives::{Address, BigIntConversionError, Bytes, B256, I256, U256};
use chrono::NaiveDateTime;
use thiserror::Error;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;
use crate::{
    db::campaigns::{Position, ProcessableCampaign},
    tasks::campaigns::process::distributor::{
        DistributablePosition, DistributeError, Distributor, FinalizedDistributionsBundle,
        NewDistributorError,
    },
    types::{ConcentratedPoolUpdatePayload, PoolUpdate, PoolUpdatePayload},
};

use super::UpdatesProcessor;

#[derive(Error, Debug)]
pub enum ActiveLiquidityError {
    #[error("No tick present in the pool targeted by campaign with id {0}")]
    NoTick(B256),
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

impl From<ConcentratedPosition> for Position {
    fn from(value: ConcentratedPosition) -> Self {
        Position {
            id: value.id,
            owner: value.owner,
            liquidity: value.liquidity,
            direct: Some(value.direct),
            lower_tick: Some(value.lower_tick),
            upper_tick: Some(value.upper_tick),
        }
    }
}

impl DistributablePosition for ConcentratedPosition {
    type Id = Bytes;

    fn id(&self) -> Self::Id {
        self.id.clone()
    }

    fn owner(&self) -> Address {
        self.owner
    }

    fn active_liquidity(
        &self,
        campaign: &ProcessableCampaign,
    ) -> Result<U256, Box<dyn std::error::Error + Send + Sync>> {
        let current_tick = campaign
            .pool
            .tick
            .ok_or(ActiveLiquidityError::NoTick(campaign.id))?;

        Ok(
            if self.lower_tick <= current_tick && self.upper_tick >= current_tick {
                self.liquidity
            } else {
                U256::ZERO
            },
        )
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

impl TryFrom<Position> for ConcentratedPosition {
    type Error = ConcentratedPositionFromPositionError;

    fn try_from(value: Position) -> Result<Self, Self::Error> {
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
pub enum NewConcentratedLiquidityUpdatesProcessorError {
    #[error("Could not convert position to concentrated liquidity position")]
    ConvertPosition(#[source] ConcentratedPositionFromPositionError),
    #[error("Could not instantiate a new distributor")]
    NewDistributor(#[source] NewDistributorError),
}

#[derive(Error, Debug)]
pub enum ProcessUpdateError {
    #[error("Could not distribute rewards")]
    Distribute(#[source] DistributeError<ConcentratedPosition>),
    #[error("Invalid delta {0}")]
    InvalidDelta(I256, #[source] BigIntConversionError),
    #[error("Tried to burn from non existing position")]
    NegativeBurn(#[source] BigIntConversionError),
    #[error("Tried to burn more than allowed on position")]
    BurnMoreThanAllowed,
    #[error("Full range pool update passed to concentrated liquidity updates processor")]
    FullRangePoolUpdate,
}

pub struct ConcentratedLiquidityUpdatesProcessor {
    distributor: Distributor<ConcentratedPosition>,
}

impl ConcentratedLiquidityUpdatesProcessor {
    pub async fn new(
        chain_id: i32,
        db: Arc<Db>,
        campaign: ProcessableCampaign,
        positions: Vec<Position>,
        updating_to: NaiveDateTime,
        staking_contracts: Vec<Address>,
    ) -> Result<Self, NewConcentratedLiquidityUpdatesProcessorError> {
        let mut converted_positions = vec![];
        for position in positions.into_iter() {
            converted_positions.push(
                position
                    .try_into()
                    .map_err(NewConcentratedLiquidityUpdatesProcessorError::ConvertPosition)?,
            );
        }

        Ok(Self {
            distributor: Distributor::new(
                chain_id,
                db.clone(),
                campaign,
                updating_to,
                converted_positions,
                staking_contracts,
            )
            .await
            .map_err(NewConcentratedLiquidityUpdatesProcessorError::NewDistributor)?,
        })
    }
}

impl UpdatesProcessor for ConcentratedLiquidityUpdatesProcessor {
    fn process_update(
        &mut self,
        update: PoolUpdate,
        staking_contracts: &[Address],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.distributor
            .distribute(update.timestamp)
            .map_err(ProcessUpdateError::Distribute)?;

        match update.payload {
            PoolUpdatePayload::FullRange(_) => Err(ProcessUpdateError::FullRangePoolUpdate)?,
            PoolUpdatePayload::Concentrated(ConcentratedPoolUpdatePayload::Liquidity {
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
            PoolUpdatePayload::Concentrated(ConcentratedPoolUpdatePayload::Transfer {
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
            PoolUpdatePayload::Concentrated(ConcentratedPoolUpdatePayload::Tick(new_tick)) => {
                self.distributor.campaign().pool.tick = Some(new_tick);
            }
        };

        Ok(())
    }

    fn finalize(
        self: Box<Self>,
    ) -> Result<FinalizedDistributionsBundle, Box<dyn std::error::Error + Send + Sync>> {
        Ok(self.distributor.finalize()?)
    }
}

#[cfg(test)]
mod test {
    use std::cmp::Ordering;

    use alloy::primitives::B256;
    use chrono::DateTime;
    use metrom_commons::types::{
        amm::Amm,
        specification::{KpiGoal, KpiSpecification, Specification},
    };

    use crate::db::campaigns::{
        AmmPool, ProcessableCampaignDistributables, Reward, UpdatedDistributions,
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
        db.expect_get_average_tvl_in_range()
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
            specification: None,
        };

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
            _ => panic!("unexpected updated assignments variant"),
        };
        let kpi_measurement = finalized.kpi_measurement;

        assert_eq!(reward_assignments.len(), 2);
        assert!(kpi_measurement.is_none());

        reward_assignments.sort_by(|a, b| a.account.cmp(&b.account));

        let first_reward_assignment = reward_assignments.first().unwrap();
        assert_eq!(first_reward_assignment.account, Address::ZERO);
        assert_eq!(first_reward_assignment.token_address, reward_token);
        assert_eq!(
            first_reward_assignment.amount,
            "5000000000000000000".parse().unwrap()
        );

        let second_reward_assignment = reward_assignments.last().unwrap();
        assert_eq!(second_reward_assignment.account, owner);
        assert_eq!(second_reward_assignment.token_address, reward_token.clone());
        assert_eq!(
            second_reward_assignment.amount,
            "5000000000000000000".parse().unwrap()
        );
    }

    #[tokio::test]
    async fn test_success_no_liquidity_points() {
        let db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: Address::random(),
                tick: Some("0".parse().unwrap()),
            },
            // 1 point
            distributables: ProcessableCampaignDistributables::Points(
                "10000000000000000000".parse().unwrap(),
            ),
            updated_at: Some(from),
            specification: None,
        };

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                1,
                Arc::new(db),
                campaign,
                vec![],
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let assignments = match assignments {
            UpdatedDistributions::Points(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
            specification: None,
        };

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            // 1 point
            distributables: ProcessableCampaignDistributables::Points(
                "10000000000000000000".parse().unwrap(),
            ),
            updated_at: Some(from),
            specification: None,
        };

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                vec![],
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut assignments = match assignments {
            UpdatedDistributions::Points(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
            specification: None,
        };

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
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
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, None).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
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
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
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
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, None).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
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
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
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
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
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
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(100.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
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
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(200.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward]),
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
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(250.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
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
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, None).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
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
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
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
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, None).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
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
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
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
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(50.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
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
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(100.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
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
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(200.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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

        let campaign = ProcessableCampaign {
            id: B256::ZERO,
            from,
            to,
            pool: AmmPool {
                dex: "amm".into(),
                amm: Amm::ConcentratedLiquidityV3,
                address: pool_address,
                tick: Some("0".parse().unwrap()),
            },
            distributables: ProcessableCampaignDistributables::Rewards(vec![reward_1, reward_2]),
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
            }),
        };

        mock_average_tvl(&mut db, chain_id, pool_address, from, to, Some(250.0)).await;

        let positions = vec![];

        let mut updater = Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                chain_id,
                Arc::new(db),
                campaign,
                positions,
                to,
                vec![],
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
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: Bytes::new(),
                            owner: first_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(
                PoolUpdate {
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    payload: PoolUpdatePayload::Concentrated(
                        ConcentratedPoolUpdatePayload::Liquidity {
                            position_id: "0x02".parse().unwrap(),
                            owner: second_owner,
                            delta: "5000000000000000000".parse().unwrap(),
                            lower_tick: I256::MINUS_ONE,
                            upper_tick: I256::ONE,
                            direct: false,
                        },
                    ),
                },
                &[],
            )
            .unwrap();

        let finalized = updater.finalize().unwrap();
        let assignments = finalized.distributions;
        let mut reward_assignments = match assignments {
            UpdatedDistributions::Rewards(value) => value,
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
