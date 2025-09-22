mod carbon;
mod concentrated;
mod full_range;
mod mixed;
mod processors;

use std::sync::Arc;

use carbon::process_carbon_amm_pool_liquidity_campaign;
use concentrated::process_concentrated_amm_pool_liquidity_campaign;
use full_range::process_full_range_amm_pool_liquidity_campaign;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        address::Address,
        amm::Amm,
        amm_pool_id::AmmPoolId,
        chain_type::ChainType,
        specification::{KpiGoal, Specification},
    },
};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;
use mixed::process_mixed_amm_pool_liquidity_campaign;
use tracing::Instrument;

use crate::{
    tasks::campaigns::process::DistributionPeriod,
    types::campaigns::{KpiMeasurement, ProcessableAmmPool, ProcessableTargetedCampaign},
    utils::f64_to_scaled_u256,
};

use super::distributor::ProcessedKpi;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[allow(clippy::too_many_arguments)]
pub async fn process_amm_pool_liquidity_campaign(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    distribution_period: DistributionPeriod,
    campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
    resolver: Arc<ResolverClient>,
    data_sources: Arc<DataSourcesRegistry>,
    additional_whitelist_items: Option<Vec<Address>>,
    additional_blacklist_items: Option<Vec<Address>>,
) -> anyhow::Result<()> {
    match campaign.target.amm {
        Amm::UniswapV3 | Amm::AlgebraIntegral | Amm::Croc | Amm::PancakeV3 | Amm::Izumi => {
            let amm_data_source = data_sources.try_get_concentrated_liquidity_processable_dex(
                chain_type,
                chain_id,
                &campaign.target.dex,
            )?;
            process_concentrated_amm_pool_liquidity_campaign(
                chain_type,
                chain_id,
                db.clone(),
                distribution_period,
                campaign,
                resolver.clone(),
                amm_data_source,
                additional_whitelist_items,
                additional_blacklist_items,
            )
            .await
        }
        Amm::Curve => {
            let amm_data_source = data_sources.try_get_full_range_liquidity_processable_dex(
                chain_type,
                chain_id,
                &campaign.target.dex,
            )?;
            process_full_range_amm_pool_liquidity_campaign(
                chain_type,
                chain_id,
                db.clone(),
                distribution_period,
                campaign,
                resolver.clone(),
                amm_data_source,
                additional_whitelist_items,
                additional_blacklist_items,
            )
            .await
        }
        Amm::Carbon => {
            let amm_data_source = data_sources.try_get_carbon_liquidity_processable_dex(
                chain_type,
                chain_id,
                &campaign.target.dex,
            )?;
            process_carbon_amm_pool_liquidity_campaign(
                chain_type,
                chain_id,
                db.clone(),
                distribution_period,
                campaign,
                resolver.clone(),
                amm_data_source,
                additional_whitelist_items,
                additional_blacklist_items,
            )
            .await
        }
        Amm::Nuri | Amm::Velodrome => {
            let amm_data_source = data_sources.try_get_mixed_liquidity_processable_dex(
                chain_type,
                chain_id,
                &campaign.target.dex,
            )?;
            process_mixed_amm_pool_liquidity_campaign(
                chain_type,
                chain_id,
                db.clone(),
                distribution_period,
                campaign,
                resolver.clone(),
                amm_data_source,
                additional_whitelist_items,
                additional_blacklist_items,
            )
            .await
        }
    }
}

pub async fn process_kpi(
    db: Arc<Db>,
    chain_type: ChainType,
    chain_id: i32,
    pool_id: AmmPoolId,
    distribution_period: DistributionPeriod,
    specification: Option<&Specification>,
) -> anyhow::Result<ProcessedKpi> {
    if let Some(kpi) = specification.and_then(|specification| specification.kpi.as_ref()) {
        let goal_reached_percentage = reached_goal_percentage(
            db.clone(),
            &kpi.goal,
            chain_type,
            chain_id,
            pool_id,
            distribution_period,
        )
        .in_current_span()
        .await?;

        let minimum_payout_percentage = kpi.minimum_payout_percentage.unwrap_or(0.0);
        let kpi_bound_percentage = 1.0 - minimum_payout_percentage;
        let kpi_reached_percentage = kpi_bound_percentage * goal_reached_percentage.clamp(0.0, 1.0);
        let distributable_percentage =
            f64_to_scaled_u256(minimum_payout_percentage + kpi_reached_percentage);

        Ok(ProcessedKpi {
            measurement: Some(KpiMeasurement {
                from: distribution_period.from,
                to: distribution_period.to,
                percentage: goal_reached_percentage,
            }),
            distributable_percentage,
        })
    } else {
        Ok(ProcessedKpi {
            measurement: None,
            distributable_percentage: U256_1_000_000,
        })
    }
}

async fn reached_goal_percentage(
    db: Arc<Db>,
    goal: &KpiGoal,
    chain_type: ChainType,
    chain_id: i32,
    pool_id: AmmPoolId,
    distribution_period: DistributionPeriod,
) -> anyhow::Result<f64> {
    Ok(match goal {
        KpiGoal::RangePoolTvl {
            lower_usd_target,
            upper_usd_target,
        } => {
            let average_tvl = db
                .get_average_amm_pool_tvl_in_range(
                    chain_type,
                    chain_id,
                    pool_id,
                    distribution_period.from,
                    distribution_period.to,
                )
                .in_current_span()
                .await?;

            if let Some(average_tvl) = average_tvl {
                let total_range = upper_usd_target - lower_usd_target;
                let reached_range = average_tvl - lower_usd_target;
                reached_range / total_range
            } else {
                // Something went wrong here, as there is no average measurement... we
                // just distribute everything to LPs as a fallback
                1.0
            }
        }
    })
}

#[cfg(test)]
mod test {
    #[macro_export]
    macro_rules! test_concentrated_liquidity_updates_processor_scenario {
        ({
            processor_type: $processor_type:ty,
            position_type: $position_type:ty,
            update_type: $update_type:ty,
            campaign: {
                from: $campaign_from:expr,
                to: $campaign_to:expr,
                specification: $campaign_specification:expr,
                pool: {
                    amm: $pool_amm:expr,
                    tick: $pool_tick:expr,
                    sqrt_price_x96: $pool_sqrt_price_x96:expr
                }
            },
            additional_whitelist_items: [$($additional_whitelist_items:expr),*],
            additional_blacklist_items: [$($additional_blacklist_items:expr),*],
            positions: [$($positions:expr),*],
            tokenized_vault_positions: [$($tokenized_vault_positions:expr),*],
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
            let chain_type = metrom_commons::types::chain_type::ChainType::Evm;
            let chain_id = 1;
            let pool_id:metrom_commons::types::amm_pool_id::AmmPoolId = Address::random().into();

            if let Some(mocked_average_tvl) = $mocked_average_tvl {
                db.expect_get_average_amm_pool_tvl_in_range()
                    .times(1)
                    .withf(move |arg_chain_type, arg_chain_id, arg_pool_id, arg_from, arg_to| {
                        assert_eq!(*arg_chain_type, chain_type);
                        assert_eq!(*arg_chain_id, chain_id);
                        assert_eq!(*arg_pool_id, pool_id);
                        assert_eq!(*arg_from, $campaign_from);
                        assert_eq!(*arg_to, $campaign_to);
                        true
                    })
                    .return_once(move |_, _, _, _, _| Ok(mocked_average_tvl));
            }

            let campaign = ProcessableTargetedCampaign {
                id: B256::ZERO,
                from: $campaign_from,
                to: $campaign_to,
                target: ProcessableAmmPool {
                    id: pool_id,
                    dex: "amm".into(),
                    amm: $pool_amm,
                    tick: $pool_tick,
                    sqrt_price_x96: $pool_sqrt_price_x96,
                },
                specification: $campaign_specification,
                updated_at: Some($campaign_from),
                distributables: if let Some(points) = $points {
                    ProcessableDistributables::Points(points)
                } else {
                    ProcessableDistributables::Rewards(vec![
                        $(Reward {
                            token_address: $reward_token_address,
                            amount: $reward_amount,
                        }),*
                    ])
                }
            };

            #[allow(unused_mut)]
            let mut positions = ConcentratedAmmPoolLiquidityPositions::default();
            $(positions.insert_base($positions);)*
            $(positions.insert_tokenized_vault($tokenized_vault_positions).unwrap();)*

            #[allow(unused_mut)]
            let mut additional_whitelist_items = vec![
                $($additional_whitelist_items,)*
            ];

            #[allow(unused_mut)]
            let mut additional_blacklist_items = vec![];
            $(additional_blacklist_items.push($additional_blacklist_items);)*

            let distribution_period = $crate::tasks::campaigns::process::process_distribution_period(
                campaign.id,
                campaign.from,
                campaign.to,
                campaign.updated_at,
                $campaign_to
            ).unwrap();
            let processed_kpi = process_kpi(
                Arc::new(db),
                chain_type,
                chain_id,
                campaign.target.id,
                distribution_period,
                campaign.specification.as_ref(),
            )
            .await
            .unwrap();
            #[allow(clippy::crate_in_macro_def)]
            let processed_whitelist_and_blacklist = crate::tasks::campaigns::process::process_whitelist_and_blacklist(
                campaign.specification.as_ref(),
                if additional_whitelist_items.is_empty() { None } else { Some(additional_whitelist_items) },
                if additional_blacklist_items.is_empty() { None } else { Some(additional_blacklist_items) },
            );

            #[allow(unused_mut)]
            let mut updater = <$processor_type>::new(
                chain_type,
                campaign,
                distribution_period,
                positions,
                processed_kpi,
                processed_whitelist_and_blacklist.whitelist,
                processed_whitelist_and_blacklist.blacklist,
            )
            .await;

            $(updater.process_update($update).unwrap();)*

            let finalized = <$processor_type as UpdatesProcessor<
                ProcessableAmmPool,
                $position_type,
                $update_type,
            >>::finalize(updater).unwrap();

            if let Some(kpi_measurement_percentage) = $kpi_measurement_percentage_assertion {
                assert_eq!(finalized.kpi_measurement.unwrap().percentage, kpi_measurement_percentage);
            } else {
                assert!(finalized.kpi_measurement.is_none());
            }

            if $points.is_none() {
                match finalized.distributions {
                    crate::types::campaigns::Distributions::Rewards(distributions) => {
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
                    crate::types::campaigns::Distributions::Points(distributions) => {
                        assert_eq!(distributions.len(), $points_assignment_length_assertion);

                        $(
                            assert!(
                                distributions.contains(&crate::types::campaigns::PointAssignment {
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

    #[macro_export]
    macro_rules! test_full_range_updates_processor_scenario {
        ({
            processor_type: $processor_type:ty,
            position_type: $position_type:ty,
            update_type: $update_type:ty,
            campaign: {
                from: $campaign_from:expr,
                to: $campaign_to:expr,
                specification: $campaign_specification:expr,
                pool: {
                    amm: $pool_amm:expr,
                    tick: $pool_tick:expr,
                    sqrt_price_x96: $pool_sqrt_price_x96:expr
                }
            },
            additional_whitelist_items: [$($additional_whitelist_items:expr),*],
            additional_blacklist_items: [$($additional_blacklist_items:expr),*],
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
            let chain_type = metrom_commons::types::chain_type::ChainType::Evm;
            let pool_id: metrom_commons::types::amm_pool_id::AmmPoolId = Address::random().into();

            if let Some(mocked_average_tvl) = $mocked_average_tvl {
                db.expect_get_average_amm_pool_tvl_in_range()
                    .times(1)
                    .withf(move |arg_chain_type, arg_chain_id, arg_pool_id, arg_from, arg_to| {
                        assert_eq!(*arg_chain_type, chain_type);
                        assert_eq!(*arg_chain_id, chain_id);
                        assert_eq!(*arg_pool_id, pool_id);
                        assert_eq!(*arg_from, $campaign_from);
                        assert_eq!(*arg_to, $campaign_to);
                        true
                    })
                    .return_once(move |_, _, _, _, _| Ok(mocked_average_tvl));
            }

            let campaign = ProcessableTargetedCampaign {
                id: B256::ZERO,
                from: $campaign_from,
                to: $campaign_to,
                target: ProcessableAmmPool {
                    id: pool_id,
                    dex: "amm".into(),
                    amm: $pool_amm,
                    tick: $pool_tick,
                    sqrt_price_x96: $pool_sqrt_price_x96,
                },
                specification: $campaign_specification,
                updated_at: Some($campaign_from),
                distributables: if let Some(points) = $points {
                    ProcessableDistributables::Points(points)
                } else {
                    ProcessableDistributables::Rewards(vec![
                        $(Reward {
                            token_address: $reward_token_address,
                            amount: $reward_amount,
                        }),*
                    ])
                }
            };

            #[allow(unused_mut)]
            let mut positions = BaseWeightedPositions::default();
            $(positions.insert($position);)*

            #[allow(unused_mut)]
            let mut additional_whitelist_items = vec![];
            $(additional_whitelist_items.insert_base($additional_whitelist_items);)*

            #[allow(unused_mut)]
            let mut additional_blacklist_items = vec![];
            $(additional_blacklist_items.insert_base($additional_blacklist_items);)*

            let distribution_period = $crate::tasks::campaigns::process::process_distribution_period(
                campaign.id,
                campaign.from,
                campaign.to,
                campaign.updated_at,
                $campaign_to
            ).unwrap();
            let processed_kpi = process_kpi(
                Arc::new(db),
                chain_type,
                chain_id,
                campaign.target.id,
                distribution_period,
                campaign.specification.as_ref(),
            )
            .await
            .unwrap();
            #[allow(clippy::crate_in_macro_def)]
            let processed_whitelist_and_blacklist = crate::tasks::campaigns::process::process_whitelist_and_blacklist(
                campaign.specification.as_ref(),
                if additional_whitelist_items.is_empty() { None } else { Some(additional_whitelist_items) },
                if additional_blacklist_items.is_empty() { None } else { Some(additional_blacklist_items) },
            );

            #[allow(unused_mut)]
            let mut updater = <$processor_type>::new(
                chain_type,
                campaign,
                distribution_period,
                positions,
                processed_kpi,
                processed_whitelist_and_blacklist.whitelist,
                processed_whitelist_and_blacklist.blacklist,
            )
            .await;

            $(updater.process_update($update).unwrap();)*

            let finalized = <$processor_type as UpdatesProcessor<
                ProcessableAmmPool,
                $position_type,
                $update_type,
            >>::finalize(updater).unwrap();

            if let Some(kpi_measurement_percentage) = $kpi_measurement_percentage_assertion {
                assert_eq!(finalized.kpi_measurement.unwrap().percentage, kpi_measurement_percentage);
            } else {
                assert!(finalized.kpi_measurement.is_none());
            }

            if $points.is_none() {
                match finalized.distributions {
                    crate::types::campaigns::Distributions::Rewards(distributions) => {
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
                    crate::types::campaigns::Distributions::Points(distributions) => {
                        assert_eq!(distributions.len(), $points_assignment_length_assertion);

                        $(
                            assert!(
                                distributions.contains(&crate::types::campaigns::PointAssignment {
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
