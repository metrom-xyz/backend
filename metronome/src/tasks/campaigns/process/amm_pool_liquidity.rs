mod carbon;
mod concentrated;
mod full_range;
mod mixed;

use std::sync::Arc;

use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        amm::Amm,
        amm_pool_id::AmmPoolId,
        campaign_target::{AmmPoolLiquidityTarget, CampaignTarget},
        chain_type::ChainType,
        specification::{Distribution, KpiGoal, Specification},
    },
};

use crate::{
    tasks::campaigns::process::{
        DistributionPeriod,
        amm_pool_liquidity::{
            carbon::CarbonAmmPoolLiquidityMarker, concentrated::ConcentratedAmmPoolLiquidityMarker,
            full_range::FullRangeAmmPoolLiquidityMarker, mixed::MixedAmmPoolLiquidityMarker,
        },
    },
    types::campaigns::{
        CampaignProcessor, KpiMeasurement, ProcessCampaignContext, ProcessedBundle,
        StoreableCampaignTarget,
    },
    utils::f64_to_ppm,
};

use super::distributor::ProcessedKpi;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

impl StoreableCampaignTarget for AmmPoolLiquidityTarget {
    fn wrap_for_update(self) -> Option<CampaignTarget> {
        Some(CampaignTarget::AmmPoolLiquidity(self))
    }
}

#[async_trait::async_trait]
impl CampaignProcessor<()> for AmmPoolLiquidityTarget {
    async fn process(
        self,
        _: (),
        context: ProcessCampaignContext,
    ) -> anyhow::Result<ProcessedBundle> {
        match self.amm {
            Amm::UniswapV3
            | Amm::AlgebraIntegral
            | Amm::Croc
            | Amm::PancakeV3
            | Amm::Izumi
            | Amm::Hyperion
            | Amm::Thala => self.process(ConcentratedAmmPoolLiquidityMarker, context),
            Amm::Carbon => self.process(CarbonAmmPoolLiquidityMarker, context),
            Amm::Nuri | Amm::Velodrome => self.process(MixedAmmPoolLiquidityMarker, context),
            Amm::BalancerV3 | Amm::Lithos | Amm::Stabull => {
                self.process(FullRangeAmmPoolLiquidityMarker, context)
            }
            Amm::Curve => anyhow::bail!("AMM Curve not supported"),
        }
        .await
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
    if let Some(specification) = specification
        && let Some(ref distribution) = specification.distribution
        && let Distribution::Kpi(kpi) = distribution
    {
        let goal_reached_percentage = reached_goal_percentage(
            db.clone(),
            &kpi.goal,
            chain_type,
            chain_id,
            pool_id,
            distribution_period,
        )
        .await?;

        let minimum_payout_percentage = kpi.minimum_payout_percentage.unwrap_or(0.0);
        let kpi_bound_percentage = 1.0 - minimum_payout_percentage;
        let kpi_reached_percentage = kpi_bound_percentage * goal_reached_percentage.clamp(0.0, 1.0);
        let distributable_percentage =
            f64_to_ppm(minimum_payout_percentage + kpi_reached_percentage);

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

            let campaign = Campaign {
                id: B256::ZERO,
                from: $campaign_from,
                to: $campaign_to,
                specification: $campaign_specification,
                updated_at: Some($campaign_from),

                distributables: if let Some(points) = $points {
                    vec![metrom_commons::types::distributable::Distributable {
                        asset: Address::ZERO_B160,
                        amount: points,
                        remaining: points,
                    }]
                } else {
                    vec![
                        $(metrom_commons::types::distributable::Distributable {
                            asset: $reward_token_address,
                            amount: $reward_amount,
                            remaining: $reward_amount,
                        }),*
                    ]
                }
            };

            let target = AmmPoolLiquidityTarget {
                pool: pool_id,
                dex: "amm".into(),
                amm: $pool_amm,
                tick: $pool_tick,
                sqrt_price_x96: $pool_sqrt_price_x96,
            };

            #[allow(unused_mut)]
            let mut positions = ConcentratedAmmPoolLiquidityPositions::default();
            $(positions.insert_base_position($positions);)*
            $(positions.insert_tokenized_vault_position($tokenized_vault_positions).unwrap();)*

            #[allow(unused_mut)]
            let mut additional_whitelist_items = vec![
                $($additional_whitelist_items,)*
            ];

            #[allow(unused_mut)]
            let mut additional_blacklist_items = vec![];
            $(additional_blacklist_items.push($additional_blacklist_items);)*

            let distribution_period = $crate::tasks::campaigns::process::process_distribution_period(
                campaign.from,
                campaign.to,
                campaign.updated_at,
                $campaign_to
            ).unwrap();
            let processed_kpi = process_kpi(
                Arc::new(db),
                chain_type,
                chain_id,
                target.pool,
                distribution_period,
                campaign.specification.as_ref(),
            )
            .await
            .unwrap();
            #[allow(clippy::crate_in_macro_def)]
            let processed_whitelist_and_blacklist = $crate::tasks::campaigns::process::process_whitelist_and_blacklist(
                campaign.specification.as_ref(),
                if additional_whitelist_items.is_empty() { None } else { Some(additional_whitelist_items) },
                if additional_blacklist_items.is_empty() { None } else { Some(additional_blacklist_items) },
            );

            let partition_weights = if let Some(weighting) = campaign
                .specification
                .as_ref()
                .and_then(|specification| specification.weighting.as_ref())
            {
                [
                    weighting.token0.try_into().unwrap(),
                    weighting.token1.try_into().unwrap(),
                    weighting.liquidity.try_into().unwrap(),
                ]
            } else {
                [U256::ZERO, U256::ZERO, U256_1_000_000]
            };

            #[allow(unused_mut)]
            let mut updater = $crate::tasks::campaigns::process::distributor::Distributor::new(
                chain_type,
                campaign,
                target,
                distribution_period,
                partition_weights,
                positions,
                Some(processed_kpi),
                processed_whitelist_and_blacklist.whitelist,
                processed_whitelist_and_blacklist.blacklist,
            )
            .await
            .unwrap();

            $(updater.process($update).unwrap();)*

            let finalized = updater.finalize().unwrap();

            if let Some(kpi_measurement_percentage) = $kpi_measurement_percentage_assertion {
                assert_eq!(finalized.kpi_measurement.unwrap().percentage, kpi_measurement_percentage);
            } else {
                assert!(finalized.kpi_measurement.is_none());
            }

            if $points.is_none() {
                assert_eq!(finalized.assignments.len(), $rewards_assignment_length_assertion);
                $(
                    assert!(
                        finalized.assignments.contains(&$crate::types::campaigns::Assignment {
                            asset: $rewards_assignment_token_address_assertion,
                            account: $rewards_assignment_account_assertion,
                            amount: $rewards_assignment_amount_assertion
                        })
                    );
                )*
            } else {
                assert_eq!(finalized.assignments.len(), $points_assignment_length_assertion);
                $(
                    assert!(
                        finalized.assignments.contains(&$crate::types::campaigns::Assignment {
                            asset: None,
                            account: $points_assignment_account_assertion,
                            amount: $points_assignment_amount_assertion
                        })
                    );
                )*
            }
        };
    }

    #[macro_export]
    macro_rules! test_full_range_updates_processor_scenario {
        ({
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

            let campaign = Campaign {
                id: B256::ZERO,
                from: $campaign_from,
                to: $campaign_to,
                specification: $campaign_specification,
                updated_at: Some($campaign_from),

                distributables: if let Some(points) = $points {
                    vec![metrom_commons::types::distributable::Distributable {
                        asset: Address::ZERO_B160,
                        amount: points,
                        remaining: points,
                    }]
                } else {
                    vec![
                        $(metrom_commons::types::distributable::Distributable {
                            asset: $reward_token_address,
                            amount: $reward_amount,
                            remaining: $reward_amount,
                        }),*
                    ]
                }
            };

            let target = AmmPoolLiquidityTarget {
                pool: pool_id,
                dex: "amm".into(),
                amm: $pool_amm,
                tick: $pool_tick,
                sqrt_price_x96: $pool_sqrt_price_x96,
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
                campaign.from,
                campaign.to,
                campaign.updated_at,
                $campaign_to
            ).unwrap();
            let processed_kpi = process_kpi(
                Arc::new(db),
                chain_type,
                chain_id,
                target.pool,
                distribution_period,
                campaign.specification.as_ref(),
            )
            .await
            .unwrap();
            #[allow(clippy::crate_in_macro_def)]
            let processed_whitelist_and_blacklist = $crate::tasks::campaigns::process::process_whitelist_and_blacklist(
                campaign.specification.as_ref(),
                if additional_whitelist_items.is_empty() { None } else { Some(additional_whitelist_items) },
                if additional_blacklist_items.is_empty() { None } else { Some(additional_blacklist_items) },
            );

            #[allow(unused_mut)]
            let mut processor = $crate::tasks::campaigns::process::distributor::Distributor::new(
                chain_type,
                campaign,
                target,
                distribution_period,
                [metrom_commons::constants::U256_1_000_000],
                positions,
                Some(processed_kpi),
                processed_whitelist_and_blacklist.whitelist,
                processed_whitelist_and_blacklist.blacklist,
            )
            .await.unwrap();

            $(processor.process($update).unwrap();)*

            let finalized = processor.finalize().unwrap();

            if let Some(kpi_measurement_percentage) = $kpi_measurement_percentage_assertion {
                assert_eq!(finalized.kpi_measurement.unwrap().percentage, kpi_measurement_percentage);
            } else {
                assert!(finalized.kpi_measurement.is_none());
            }

            if $points.is_none() {
                assert_eq!(finalized.assignments.len(), $rewards_assignment_length_assertion);
                $(
                    assert!(
                        finalized.assignments.contains(&$crate::types::campaigns::Assignment {
                            asset: $rewards_assignment_token_address_assertion,
                            account: $rewards_assignment_account_assertion,
                            amount: $rewards_assignment_amount_assertion
                        })
                    );
                )*
            } else {
                assert_eq!(finalized.assignments.len(), $points_assignment_length_assertion);
                $(
                    assert!(
                        finalized.assignments.contains(&$crate::types::campaigns::Assignment {
                            asset: Address::ZERO_B160,
                            account: $points_assignment_account_assertion,
                            amount: $points_assignment_amount_assertion
                        })
                    );
                )*
            }
        };
    }
}
