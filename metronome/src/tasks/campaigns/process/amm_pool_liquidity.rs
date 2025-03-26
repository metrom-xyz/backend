mod concentrated;
mod full_range;

use std::sync::Arc;

use chrono::NaiveDateTime;
use concentrated::ConcentratedUpdatesProcessor;
use full_range::FullRangeUpdatesProcessor;
use metrom_commons::{
    types::{
        amm::Amm,
        amm_pool_id::AmmPoolId,
        specification::{KpiGoal, Specification},
    },
    utils::f64_to_scaled_u256,
};
use metrom_resolver_client::ResolverClient;
use tracing::Instrument;

use crate::{
    constants::ONE_MILLION,
    db::UpdatedPositions,
    protocols_subgraph_registry::ProtocolsSubgraphRegistry,
    types::campaigns::{
        KpiMeasurement, ProcessableAmmPool, ProcessableCampaign, ProcessableTarget,
        ProcessableTargetedCampaign,
    },
};

use super::{
    distribution_period::{process_distribution_period, DistributionPeriod},
    distributor::ProcessedKpi,
    updates_processor::UpdatesProcessor,
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[allow(clippy::too_many_arguments)]
pub async fn process_amm_pool_liquidity_campaign(
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
    resolver_client: Arc<ResolverClient>,
    protocols_subgraphs_registry: Arc<ProtocolsSubgraphRegistry>,
) -> anyhow::Result<()> {
    match campaign.target.amm {
        Amm::UniswapV3 | Amm::AlgebraIntegral => {
            process_concentrated_liquidity_amm_pool_liquidity_campaign(
                chain_id,
                db.clone(),
                to_timestamp,
                campaign,
                resolver_client.clone(),
                protocols_subgraphs_registry.clone(),
            )
            .await
        }
        Amm::Curve => {
            process_full_range_liquidity_amm_pool_liquidity_campaign(
                chain_id,
                db.clone(),
                to_timestamp,
                campaign,
                resolver_client.clone(),
                protocols_subgraphs_registry.clone(),
            )
            .await
        }
        other => Err(anyhow::anyhow!("AMM {other} is not supported")),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn process_concentrated_liquidity_amm_pool_liquidity_campaign(
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    mut campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
    resolver_client: Arc<ResolverClient>,
    protocols_subgraph_registry: Arc<ProtocolsSubgraphRegistry>,
) -> anyhow::Result<()> {
    let amm_subgraph_client =
        protocols_subgraph_registry.try_get_concentrated_amm(campaign.target.dex.clone())?;

    let positions = if campaign.updated_at.is_some() {
        db.get_campaign_concentrated_amm_pool_liquidity_positions(chain_id, campaign.id)
            .in_current_span()
            .await?
    } else {
        tracing::info!("Activating campaign with id {}", campaign.id);

        let campaign_activation_block = resolver_client
            .resolve_block_at(chain_id, campaign.from)
            .await?;

        let pool_tick = amm_subgraph_client
            .fetch_pool_tick_at_block(campaign_activation_block.number, campaign.target.id)
            .in_current_span()
            .await?;
        campaign.target.tick = Some(pool_tick);

        let positions = amm_subgraph_client
            .fetch_initial_campaign_positions(campaign_activation_block.number, campaign.target.id)
            .in_current_span()
            .await?;

        campaign.updated_at = Some(campaign.from);

        positions
    };

    let distribution_period = process_distribution_period(&campaign, to_timestamp)?;

    if distribution_period.duration == 0.0 {
        tracing::info!("Empty range for campaign, skipping processing cycle");
        return Ok(());
    }

    let campaign_pool_id = campaign.target.id;

    let processed_kpi = process_kpi(
        db.clone(),
        chain_id,
        campaign.target.id,
        distribution_period,
        campaign.specification.as_ref(),
    )
    .in_current_span()
    .await?;

    let mut updates_processor =
        ConcentratedUpdatesProcessor::new(campaign, distribution_period, positions, processed_kpi)
            .in_current_span()
            .await;

    let updates = amm_subgraph_client
        .fetch_pool_updates_in_range(
            campaign_pool_id,
            distribution_period.from,
            distribution_period.to,
        )
        .in_current_span()
        .await?;

    for update in updates.into_iter() {
        updates_processor.process_update(update)?;
    }

    let finalized_updates_bundle = updates_processor.finalize()?;

    db.save_processed_campaign(
        chain_id,
        ProcessableCampaign {
            id: finalized_updates_bundle.campaign.id,
            from: finalized_updates_bundle.campaign.from,
            to: finalized_updates_bundle.campaign.to,
            target: ProcessableTarget::AmmPoolLiquidity(finalized_updates_bundle.campaign.target),
            specification: finalized_updates_bundle.campaign.specification,
            updated_at: finalized_updates_bundle.campaign.updated_at,
            distributables: finalized_updates_bundle.campaign.distributables,
        },
        finalized_updates_bundle.distributions,
        UpdatedPositions::ConcentratedAmmPoolLiquidity(finalized_updates_bundle.positions),
        finalized_updates_bundle.kpi_measurement,
    )
    .in_current_span()
    .await
}

pub async fn process_full_range_liquidity_amm_pool_liquidity_campaign(
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    mut campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
    resolver_client: Arc<ResolverClient>,
    protocols_subgraph_registry: Arc<ProtocolsSubgraphRegistry>,
) -> anyhow::Result<()> {
    let amm_subgraph_client =
        protocols_subgraph_registry.try_get_full_range_amm(campaign.target.dex.clone())?;

    let positions = if campaign.updated_at.is_some() {
        db.get_campaign_full_range_amm_pool_liquidity_positions(chain_id, campaign.id)
            .in_current_span()
            .await?
    } else {
        tracing::info!("Activating campaign with id {}", campaign.id);

        let campaign_activation_block = resolver_client
            .resolve_block_at(chain_id, campaign.from)
            .await?;

        let positions = amm_subgraph_client
            .fetch_initial_campaign_positions(campaign_activation_block.number, campaign.target.id)
            .in_current_span()
            .await?;

        campaign.updated_at = Some(campaign.from);

        positions
    };

    let distribution_period = process_distribution_period(&campaign, to_timestamp)?;

    if distribution_period.duration == 0.0 {
        tracing::info!("Empty range for campaign, skipping processing cycle");
        return Ok(());
    }

    let campaign_pool_id = campaign.target.id;

    let processed_kpi = process_kpi(
        db.clone(),
        chain_id,
        campaign.target.id,
        distribution_period,
        campaign.specification.as_ref(),
    )
    .in_current_span()
    .await?;

    let mut updates_processor =
        FullRangeUpdatesProcessor::new(campaign, distribution_period, positions, processed_kpi)
            .in_current_span()
            .await;

    let updates = amm_subgraph_client
        .fetch_pool_updates_in_range(
            campaign_pool_id,
            distribution_period.from,
            distribution_period.to,
        )
        .in_current_span()
        .await?;

    for update in updates.into_iter() {
        updates_processor.process_update(update)?;
    }

    let finalized_updates_bundle = updates_processor.finalize()?;

    db.save_processed_campaign(
        chain_id,
        ProcessableCampaign {
            id: finalized_updates_bundle.campaign.id,
            from: finalized_updates_bundle.campaign.from,
            to: finalized_updates_bundle.campaign.to,
            target: ProcessableTarget::AmmPoolLiquidity(finalized_updates_bundle.campaign.target),
            specification: finalized_updates_bundle.campaign.specification,
            updated_at: finalized_updates_bundle.campaign.updated_at,
            distributables: finalized_updates_bundle.campaign.distributables,
        },
        finalized_updates_bundle.distributions,
        UpdatedPositions::FullRangeAmmPoolLiquidity(finalized_updates_bundle.positions),
        finalized_updates_bundle.kpi_measurement,
    )
    .in_current_span()
    .await
}

pub async fn process_kpi(
    db: Arc<Db>,
    chain_id: i32,
    pool_id: AmmPoolId,
    distribution_period: DistributionPeriod,
    specification: Option<&Specification>,
) -> anyhow::Result<ProcessedKpi> {
    if let Some(kpi) = specification.and_then(|specification| specification.kpi.as_ref()) {
        let goal_reached_percentage = reached_goal_percentage(
            db.clone(),
            &kpi.goal,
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
            distributable_percentage: ONE_MILLION,
        })
    }
}

async fn reached_goal_percentage(
    db: Arc<Db>,
    goal: &KpiGoal,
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
    macro_rules! test_updates_processor_scenario {
        ({
            processor_type: $processor_type:ty,
            campaign: {
                from: $campaign_from:expr,
                to: $campaign_to:expr,
                specification: $campaign_specification:expr,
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
            let pool_id = metrom_commons::types::amm_pool_id::AmmPoolId::Address(Address::random());

            if let Some(mocked_average_tvl) = $mocked_average_tvl {
                db.expect_get_average_amm_pool_tvl_in_range()
                    .times(1)
                    .withf(move |arg_chain_id, arg_pool_id, arg_from, arg_to| {
                        assert_eq!(*arg_chain_id, chain_id);
                        assert_eq!(*arg_pool_id, pool_id);
                        assert_eq!(*arg_from, $campaign_from);
                        assert_eq!(*arg_to, $campaign_to);
                        true
                    })
                    .return_once(move |_, _, _, _| Ok(mocked_average_tvl));
            }

            let campaign = ProcessableTargetedCampaign {
                id: B256::ZERO,
                from: $campaign_from,
                to: $campaign_to,
                target: ProcessableAmmPool {
                    id: pool_id,
                    dex: "amm".into(),
                    amm: $pool_amm,
                    tick: $pool_tick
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

            let positions = vec![$($position),*];

            let distribution_period = crate::tasks::campaigns::process::distribution_period::process_distribution_period(&campaign, $campaign_to).unwrap();
            let processed_kpi = process_kpi(
                Arc::new(db),
                chain_id,
                campaign.target.id,
                distribution_period,
                campaign.specification.as_ref(),
            )
            .await
            .unwrap();

            #[allow(unused_mut)]
            let mut updater = <$processor_type>::new(
                campaign,
                distribution_period,
                positions,
                processed_kpi
            )
            .await;

            $(updater.process_update($update).unwrap();)*

            let finalized = updater.finalize().unwrap();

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
