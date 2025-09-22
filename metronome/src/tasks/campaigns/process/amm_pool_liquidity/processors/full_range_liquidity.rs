use alloy::primitives::{I256, U256};
use anyhow::Context;
use metrom_commons::types::{
    address::Address,
    chain_type::ChainType,
    positions::{BaseWeightedPosition, BaseWeightedPositions, TokenizedVaultPosition},
};
use metrom_data_sources::traits::{BaseUpdateEvent, Update, alm::TokenizedVaultUpdateEvent};
use tracing::Instrument;

use crate::{
    tasks::campaigns::process::{
        DistributionPeriod,
        distributor::{
            DistributablePosition, Distributor, FinalizedDistributionsBundle, ProcessedKpi,
        },
        updates_processor::UpdatesProcessor,
    },
    types::campaigns::{ProcessableAmmPool, ProcessableTargetedCampaign},
};

impl DistributablePosition<ProcessableAmmPool> for BaseWeightedPosition {
    fn owner(&self) -> Address {
        self.owner
    }

    fn active_weight(
        &self,
        _campaign: &ProcessableTargetedCampaign<ProcessableAmmPool>,
    ) -> anyhow::Result<U256> {
        Ok(self.virtual_weight())
    }
}

#[allow(unused)]
pub struct FullRangeLiquidityUpdatesProcessor(
    Distributor<ProcessableAmmPool, BaseWeightedPosition>,
);

impl FullRangeLiquidityUpdatesProcessor {
    pub async fn new(
        chain_type: ChainType,
        campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
        distribution_period: DistributionPeriod,
        positions: BaseWeightedPositions,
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
                Some(processed_kpi),
                whitelist,
                blacklist,
            )
            .in_current_span()
            .await,
        )
    }
}

impl UpdatesProcessor<ProcessableAmmPool, BaseWeightedPosition, BaseUpdateEvent>
    for FullRangeLiquidityUpdatesProcessor
{
    fn process_update(&mut self, update: Update<BaseUpdateEvent>) -> anyhow::Result<()> {
        self.0.distribute(update.timestamp)?;

        let positions = self.0.positions();

        match update.event {
            BaseUpdateEvent::LiquidityChange {
                position_id,
                owner,
                delta,
                tokenized_vault_id,
            } => match positions.base_position_by_id(&position_id) {
                Some(position) => {
                    position.apply_weight_delta_no_negative_weight(delta)?;
                }
                None => {
                    let resolved_delta: U256 = delta.try_into().with_context(|| {
                        format!(
                            "Negative delta for new position with id {position_id} for owner {owner}",
                        )
                    })?;

                    positions.insert_base(BaseWeightedPosition::new_non_negative(
                        position_id,
                        owner,
                        resolved_delta,
                        tokenized_vault_id,
                    ));
                }
            },
            BaseUpdateEvent::LiquidityTransfer { from, to, amount } => {
                let signed_amount = I256::from_raw(amount);

                match positions.base_position_by_id(&from.into()) {
                    None => {
                        return Err(anyhow::anyhow!(
                            "No source position owned by {from} while processing a liquidity transfer event"
                        ));
                    }
                    Some(position) => {
                        position.apply_weight_delta_no_negative_weight(-signed_amount)?;
                    }
                }

                let to_bytes = to.into();
                match positions.base_position_by_id(&to_bytes) {
                    Some(position) => {
                        position.apply_weight_delta_no_negative_weight(signed_amount)?
                    }
                    None => positions.insert_base(BaseWeightedPosition::new_non_negative(
                        to_bytes, to, amount, None,
                    )),
                };
            }

            BaseUpdateEvent::TokenizedVault(event) => match event {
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
                                format!("Negative delta for new ALM position for owner {owner}")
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
    ) -> anyhow::Result<FinalizedDistributionsBundle<ProcessableAmmPool, BaseWeightedPosition>>
    {
        self.0.finalize()
    }
}

#[cfg(test)]
mod test {
    use std::{cmp::Ordering, sync::Arc};

    use alloy::primitives::B256;
    use chrono::{DateTime, NaiveDateTime};
    use metrom_commons::types::{
        amm::Amm,
        amm_pool_id::AmmPoolId,
        chain_type::ChainType,
        specification::{KpiGoal, KpiSpecification, Specification},
    };

    #[mockall_double::double]
    use crate::db::Db;
    use crate::{
        tasks::campaigns::process::{amm_pool_liquidity::process_kpi, process_distribution_period},
        test_full_range_updates_processor_scenario,
        types::campaigns::{Distributions, ProcessableDistributables, Reward},
    };

    use super::*;

    async fn mock_average_tvl(
        db: &mut Db,
        chain_type: ChainType,
        chain_id: i32,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
        tvl: Option<f64>,
    ) {
        db.expect_get_average_amm_pool_tvl_in_range()
            .times(1)
            .withf(
                move |arg_chain_type, arg_chain_id, arg_pool_id, arg_from, arg_to| {
                    assert_eq!(*arg_chain_type, chain_type);
                    assert_eq!(*arg_chain_id, chain_id);
                    assert_eq!(*arg_pool_id, pool_id);
                    assert_eq!(*arg_from, from);
                    assert_eq!(*arg_to, to);
                    true
                },
            )
            .return_once(move |_, _, _, _, _| Ok(tvl));
    }

    #[tokio::test]
    async fn test_success_no_liquidity() {
        let reward_token = Address::random();
        let owner = Address::random();

        test_full_range_updates_processor_scenario!({
            processor_type: FullRangeLiquidityUpdatesProcessor,
            position_type: BaseWeightedPosition,
            update_type: BaseUpdateEvent,
            campaign: {
                from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                to: DateTime::from_timestamp(10, 0).unwrap().naive_utc(),
                specification: None,
                pool: {
                    amm: Amm::Curve,
                    tick: Some("0".parse().unwrap()),
                    sqrt_price_x96: Some(U256::ZERO)
                }
            },
            additional_whitelist_items: [],
            additional_blacklist_items: [],
            positions: [],
            points: None::<U256>,
            rewards: [{
                token_address: reward_token,
                amount: "10000000000000000000".parse().unwrap()
            }],
            mocked_average_tvl: None,
            updates: [
                // simulate a position creation at second 5 with 5 liquidity units
                Update {
                    id: U256::ZERO,
                    timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                    event:
                        BaseUpdateEvent::LiquidityChange {
                            position_id: owner.into(),
                            owner,
                            delta: "5000000000000000000".parse().unwrap(),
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
                            account: Address::ZERO_B160,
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
                amm: Amm::UniswapV3,
                id: Address::random().into(),
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
            },
            // 1 point
            distributables: ProcessableDistributables::Points(
                "10000000000000000000".parse().unwrap(),
            ),
            updated_at: Some(from),
            specification: None,
        };

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: owner.into(),
                    owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward]),
            updated_at: Some(from),
            specification: None,
        };

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            chain_id,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
        let pool_id = Address::random().into();

        let campaign = ProcessableTargetedCampaign {
            id: B256::ZERO,
            from,
            to,
            target: ProcessableAmmPool {
                dex: "amm".into(),
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
            },
            // 1 point
            distributables: ProcessableDistributables::Points(
                "10000000000000000000".parse().unwrap(),
            ),
            updated_at: Some(from),
            specification: None,
        };

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            chain_id,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
            },
            distributables: ProcessableDistributables::Rewards(vec![reward_1, reward_2]),
            updated_at: Some(from),
            specification: None,
        };

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            chain_id,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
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
                weighting: None,
            }),
        };

        mock_average_tvl(&mut db, ChainType::Evm, chain_id, pool_id, from, to, None).await;

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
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
                weighting: None,
            }),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(50.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO_B160);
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
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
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
                weighting: None,
            }),
        };

        mock_average_tvl(&mut db, ChainType::Evm, chain_id, pool_id, from, to, None).await;

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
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
                weighting: None,
            }),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(50.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO_B160);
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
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
                weighting: None,
            }),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(50.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO_B160);
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, -0.5);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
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
                weighting: None,
            }),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(100.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
        assert_eq!(recoverable_reward_assignment.account, Address::ZERO_B160);
        assert_eq!(recoverable_reward_assignment.token_address, reward_token);
        assert_eq!(
            recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );

        assert_eq!(kpi_measurement.unwrap().percentage, 0.0);
    }

    #[tokio::test]
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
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
                weighting: None,
            }),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(200.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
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
                weighting: None,
            }),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(250.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_no_measurements_multiple_rewards()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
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
                weighting: None,
            }),
        };

        mock_average_tvl(&mut db, ChainType::Evm, chain_id, pool_id, from, to, None).await;

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_multiple_rewards()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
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
                weighting: None,
            }),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(50.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
        assert_eq!(recoverable_reward_assignment_1.account, Address::ZERO_B160);
        assert_eq!(
            recoverable_reward_assignment_1.token_address,
            reward_token_1
        );
        assert_eq!(
            recoverable_reward_assignment_1.amount,
            "5000000000000000000".parse().unwrap()
        );

        let recoverable_reward_assignment_2 = reward_assignments_iter.next().unwrap();
        assert_eq!(recoverable_reward_assignment_2.account, Address::ZERO_B160);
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
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_no_measurements_multiple_rewards()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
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
                weighting: None,
            }),
        };

        mock_average_tvl(&mut db, ChainType::Evm, chain_id, pool_id, from, to, None).await;

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
    async fn test_success_multiple_with_range_tvl_kpi_with_minimum_payout_with_measurements_multiple_review()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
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
                weighting: None,
            }),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(50.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
        assert_eq!(
            first_recoverable_reward_assignment.account,
            Address::ZERO_B160
        );
        assert_eq!(
            first_recoverable_reward_assignment.token_address,
            reward_token_1
        );
        assert_eq!(
            first_recoverable_reward_assignment.amount,
            "2500000000000000000".parse().unwrap()
        );

        let second_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(
            second_recoverable_reward_assignment.account,
            Address::ZERO_B160
        );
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_below_lower_bound_multiple_rewards()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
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
                weighting: None,
            }),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(50.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
        assert_eq!(
            first_recoverable_reward_assignment.account,
            Address::ZERO_B160
        );
        assert_eq!(
            first_recoverable_reward_assignment.token_address,
            reward_token_1
        );
        assert_eq!(
            first_recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );

        let second_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(
            second_recoverable_reward_assignment.account,
            Address::ZERO_B160
        );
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_lower_bound_multiple_rewards()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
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
                weighting: None,
            }),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(100.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
        assert_eq!(
            first_recoverable_reward_assignment.account,
            Address::ZERO_B160
        );
        assert_eq!(
            first_recoverable_reward_assignment.token_address,
            reward_token_1
        );
        assert_eq!(
            first_recoverable_reward_assignment.amount,
            "10000000000000000000".parse().unwrap()
        );

        let second_recoverable_reward_assignment = reward_assignments_iter.next().unwrap();
        assert_eq!(
            second_recoverable_reward_assignment.account,
            Address::ZERO_B160
        );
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_at_upper_bound_multiple_rewards()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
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
                weighting: None,
            }),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(200.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
    async fn test_success_multiple_with_range_tvl_kpi_no_minimum_payout_with_measurements_above_upper_bound_multiple_rewards()
     {
        let mut db = Db::default();

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(10, 0).unwrap().naive_utc();
        let chain_id = 1;
        let pool_id = Address::random().into();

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
                amm: Amm::UniswapV3,
                id: pool_id,
                tick: Some("0".parse().unwrap()),
                sqrt_price_x96: Some(U256::ZERO),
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
                weighting: None,
            }),
        };

        mock_average_tvl(
            &mut db,
            ChainType::Evm,
            chain_id,
            pool_id,
            from,
            to,
            Some(250.0),
        )
        .await;

        let distribution_period = process_distribution_period(
            campaign.id,
            campaign.from,
            campaign.to,
            campaign.updated_at,
            campaign.to,
        )
        .unwrap();
        let processed_kpi = process_kpi(
            Arc::new(db),
            ChainType::Evm,
            1,
            campaign.target.id,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await
        .unwrap();

        let mut updater = Box::new(
            FullRangeLiquidityUpdatesProcessor::new(
                ChainType::Evm,
                campaign,
                distribution_period,
                BaseWeightedPositions::default(),
                processed_kpi,
                None,
                None,
            )
            .await,
        );

        let first_owner = "0x0000000000000000000000000000000000000001"
            .parse::<Address>()
            .unwrap();
        let second_owner = "0x0000000000000000000000000000000000000002"
            .parse::<Address>()
            .unwrap();

        // simulate a position creation at second 0 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: first_owner.into(),
                    owner: first_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
            .unwrap();

        // simulate a position creation at second 5 with 5 liquidity units

        updater
            .process_update(Update {
                id: U256::ZERO,
                timestamp: DateTime::from_timestamp(5, 0).unwrap().naive_utc(),
                event: BaseUpdateEvent::LiquidityChange {
                    position_id: second_owner.into(),
                    owner: second_owner,
                    delta: "5000000000000000000".parse().unwrap(),
                    tokenized_vault_id: None,
                },
            })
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
