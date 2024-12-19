pub mod concentrated_liquidity;
pub mod full_range_liquidity;

use alloy::primitives::Address;

use crate::types::PoolUpdate;

use super::distributor::FinalizedDistributionsBundle;

#[async_trait::async_trait]
pub trait UpdatesProcessor: Send + Sync {
    fn process_update(
        &mut self,
        update: PoolUpdate,
        staking_contracts: &[Address],
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>>;

    fn finalize(
        self: Box<Self>,
    ) -> Result<FinalizedDistributionsBundle, Box<dyn std::error::Error + Send + Sync>>;
}

#[cfg(test)]
mod test {
    #[macro_export]
    macro_rules! test_updates_processor_scenario {
        ({
            processor_type: $processor_type:ty,
            campaign: {
                from: $campaign_from:expr,
                to: $campaign_to:expr,
                specification: $campaign_specification:expr,
                staking_contracts: $campaign_staking_contracts:expr,
                pool: {
                    amm: $pool_amm:expr,
                    tick: $pool_tick:expr
                }
            },
            positions: [$($position:expr),*],
            points: $points:expr,
            rewards: [
                $({
                    token_address: $reward_token_address:expr,
                    amount: $reward_amount:expr
                }),*
            ],
            mocked_average_tvl: $mocked_average_tvl:expr,
            updates: [
                $($update:expr),*
            ],
            assertions: {
                kpi_measurement_percentage: $kpi_measurement_percentage_assertion:expr,
                rewards_distributions: {
                    length: $rewards_assignment_length_assertion:expr,
                    matches: [
                        $({
                            account: $rewards_assignment_account_assertion:expr,
                            token_address: $rewards_assignment_token_address_assertion:expr,
                            amount: $rewards_assignment_amount_assertion:expr
                        }),*
                    ]
                },
                points_distributions: {
                    length: $points_assignment_length_assertion:expr,
                    matches: [
                        $({
                            account: $points_assignment_account_assertion:expr,
                            amount: $points_assignment_amount_assertion:expr
                        }),*
                    ]
                }
            }
        }) => {
            let mut db = Db::default();
            let chain_id = 1;
            let pool_address = Address::random();

            if let Some(mocked_average_tvl) = $mocked_average_tvl {
                db.expect_get_average_tvl_in_range()
                    .times(1)
                    .withf(move |arg_chain_id, arg_pool_address, arg_from, arg_to| {
                        assert_eq!(*arg_chain_id, chain_id);
                        assert_eq!(*arg_pool_address, pool_address);
                        assert_eq!(*arg_from, $campaign_from);
                        assert_eq!(*arg_to, $campaign_to);
                        true
                    })
                    .return_once(move |_, _, _, _| Ok(mocked_average_tvl));
            }

            let campaign = ProcessableCampaign {
                id: B256::ZERO,
                from: $campaign_from,
                to: $campaign_to,
                pool: AmmPool {
                    address: pool_address,
                    dex: "amm".into(),
                    amm: $pool_amm,
                    tick: $pool_tick
                },
                specification: $campaign_specification,
                updated_at: Some($campaign_from),
                distributables: if let Some(points) = $points {
                    ProcessableCampaignDistributables::Points(points)
                } else {
                    ProcessableCampaignDistributables::Rewards(vec![
                        $(Reward {
                            token_address: $reward_token_address,
                            amount: $reward_amount,
                        }),*
                    ])
                }
            };

            let positions = vec![$($position),*];

            #[allow(unused_mut)]
            let mut updater = Box::new(
                <$processor_type>::new(
                    chain_id,
                    Arc::new(db),
                    campaign,
                    positions,
                    $campaign_to,
                    $campaign_staking_contracts
                )
                .await
                .unwrap()
            );

            $(updater.process_update($update, &$campaign_staking_contracts).unwrap();)*

            let finalized = updater.finalize().unwrap();

            if let Some(kpi_measurement_percentage) = $kpi_measurement_percentage_assertion {
                assert_eq!(finalized.kpi_measurement.unwrap().percentage, kpi_measurement_percentage);
            } else {
                assert!(finalized.kpi_measurement.is_none());
            }

            if $points.is_none() {
                match finalized.distributions {
                    crate::db::campaigns::UpdatedDistributions::Rewards(distributions) => {
                        assert_eq!(distributions.len(), $rewards_assignment_length_assertion);

                        $(
                            assert!(
                                distributions.contains(&metrom_commons::types::merkle_tree::RewardAssignment {
                                    account: $rewards_assignment_account_assertion,
                                    token_address: $rewards_assignment_token_address_assertion,
                                    amount: $rewards_assignment_amount_assertion
                                })
                            );
                        )*
                    },
                    _ => panic!("unexpected updated distributions variant (expected rewards, got points)"),
                };
            } else {
                match finalized.distributions {
                    crate::db::campaigns::UpdatedDistributions::Points(distributions) => {
                        assert_eq!(distributions.len(), $points_assignment_length_assertion);

                        $(
                            assert!(
                                distributions.contains(&crate::db::campaigns::PointAssignment {
                                    account: $points_assignment_account_assertion,
                                    amount: $points_assignment_amount_assertion
                                })
                            );
                        )*
                    },
                    _ => panic!("unexpected updated distributions variant (expected points, got rewards)"),
                };
            }
        };
    }
}
