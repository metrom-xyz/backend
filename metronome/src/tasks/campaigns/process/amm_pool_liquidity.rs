mod concentrated_liquidity;
mod stableswap;

use std::sync::Arc;

use alloy::primitives::Address;
use chrono::NaiveDateTime;
use concentrated_liquidity::{
    ConcentratedLiquidityUpdatesProcessor, ConcentratedPositionFromPositionError,
};
use metrom_commons::{
    types::{
        amm::Amm,
        specification::{KpiGoal, Specification},
    },
    utils::f64_to_scaled_u256,
};
use stableswap::StableSwapLiquidityUpdatesProcessor;
use thiserror::Error;
use tracing::Instrument;

use crate::{
    amms_registry::{AmmInfo, AmmsRegistry, AmmsRegistryError},
    constants::ONE_MILLION,
    db::{campaigns::process::SaveProcessedCampaignsError, ReadDbError},
    subgraph::{
        amms::{
            FetchInitialCampaignAmmPoolLiquidityPositionsError, FetchPoolTickAtBlockError,
            FetchPoolUpdatesInRangeError,
        },
        BlocksSubgraphClient, FetchBlockAtError,
    },
    types::{
        campaigns::{
            KpiMeasurement, ProcessableAmmPool, ProcessableCampaign, ProcessableTarget,
            ProcessableTargetedCampaign,
        },
        positions::{AmmPoolLiquidityPosition, UpdatedPositions},
        updates::AmmPoolUpdate,
    },
};

use super::{
    distribution_period::{
        process_distribution_period, DistributionPeriod, ProcessDistributionPeriodError,
    },
    distributor::ProcessedKpi,
    updates_processor::UpdatesProcessor,
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[derive(Error, Debug)]
pub enum ProcessAmmPoolLiquidityCampaignError {
    #[error("Could not get AMM info")]
    NoAmmInfo(#[source] AmmsRegistryError),
    #[error("Could not activate campaign")]
    ActivateCampaign(#[source] ActivateAmmPoolLiquidityCampaignError),
    #[error("Could not get positions from database")]
    GetPositions(#[source] ReadDbError),
    #[error("Could not process distribution period")]
    GetDistributionPeriod(#[source] ProcessDistributionPeriodError),
    #[error("Could not process KPI")]
    ProcessKpi(#[source] ReadDbError),
    #[error("Could not instantiate concentrated liquidity updates processor")]
    NewConcentratedLiquidityUpdatesProcessor(#[source] ConcentratedPositionFromPositionError),
    #[error("Could not fetch the on-chain events in range")]
    FetchPoolUpdatesInRange(#[source] FetchPoolUpdatesInRangeError),
    #[error("Could not process an on-chain event")]
    ProcessUpdate(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("Could not finalize the on-chain updates processor")]
    FinalizeUpdatesProcessor(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("Could not update the campaign in the database")]
    UpdateDatabase(#[source] SaveProcessedCampaignsError),
}

#[allow(clippy::too_many_arguments)]
pub async fn process_amm_pool_liquidity_campaign(
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    mut campaign: ProcessableTargetedCampaign<ProcessableAmmPool>,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    amms_registry: Arc<AmmsRegistry>,
) -> Result<(), ProcessAmmPoolLiquidityCampaignError> {
    let amm_info = amms_registry
        .try_get(campaign.target.dex.clone(), campaign.target.amm)
        .map_err(ProcessAmmPoolLiquidityCampaignError::NoAmmInfo)?;

    let positions = if campaign.updated_at.is_some() {
        db.get_campaign_amm_pool_liquidity_positions(chain_id, campaign.id)
            .in_current_span()
            .await
            .map_err(ProcessAmmPoolLiquidityCampaignError::GetPositions)?
    } else {
        activate_campaign(&mut campaign, amm_info, blocks_subgraph_client.clone())
            .in_current_span()
            .await
            .map_err(ProcessAmmPoolLiquidityCampaignError::ActivateCampaign)?
    };

    let distribution_period = process_distribution_period(&campaign, to_timestamp)
        .map_err(ProcessAmmPoolLiquidityCampaignError::GetDistributionPeriod)?;

    if distribution_period.duration == 0.0 {
        tracing::info!("Empty range for campaign, skipping processing cycle");
        return Ok(());
    }

    let campaign_pool_address = campaign.target.address;

    let processed_kpi = process_kpi(
        db.clone(),
        chain_id,
        campaign.target.address,
        distribution_period,
        campaign.specification.as_ref(),
    )
    .in_current_span()
    .await
    .map_err(ProcessAmmPoolLiquidityCampaignError::ProcessKpi)?;

    let mut updates_processor: Box<
        dyn UpdatesProcessor<ProcessableAmmPool, AmmPoolLiquidityPosition, AmmPoolUpdate>,
    > = match campaign.target.amm {
        Amm::ConcentratedLiquidityV3 => Box::new(
            ConcentratedLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                positions,
                amm_info.staking_contracts.clone(),
                processed_kpi,
            )
            .in_current_span()
            .await
            .map_err(
                ProcessAmmPoolLiquidityCampaignError::NewConcentratedLiquidityUpdatesProcessor,
            )?,
        ),
        Amm::StableSwap => Box::new(
            StableSwapLiquidityUpdatesProcessor::new(
                campaign,
                distribution_period,
                positions,
                amm_info.staking_contracts.clone(),
                processed_kpi,
            )
            .in_current_span()
            .await
            .unwrap(),
        ),
        Amm::Croc | Amm::Curve => panic!("Croc and Curve are not yet supported, add support"),
    };

    let updates = amm_info
        .subgraph_client
        .fetch_pool_updates_in_range(
            campaign_pool_address,
            distribution_period.from,
            distribution_period.to,
        )
        .in_current_span()
        .await
        .map_err(ProcessAmmPoolLiquidityCampaignError::FetchPoolUpdatesInRange)?;

    for update in updates.into_iter() {
        updates_processor
            .process_update(update, &amm_info.staking_contracts)
            .map_err(ProcessAmmPoolLiquidityCampaignError::ProcessUpdate)?;
    }

    let finalized_updates_bundle = updates_processor
        .finalize()
        .map_err(ProcessAmmPoolLiquidityCampaignError::FinalizeUpdatesProcessor)?;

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
        UpdatedPositions::AmmPoolLiquidity(finalized_updates_bundle.positions),
        finalized_updates_bundle.kpi_measurement,
    )
    .in_current_span()
    .await
    .map_err(ProcessAmmPoolLiquidityCampaignError::UpdateDatabase)
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum ActivateAmmPoolLiquidityCampaignError {
    #[error("Could not fetch campaign's activation block")]
    FetchActivationBlock(#[source] FetchBlockAtError),
    #[error("Could not fetch campaign pool's tick at activation block")]
    FetchPoolTick(#[source] FetchPoolTickAtBlockError),
    #[error("Could not fetch campaign positions at activation block")]
    FetchPositions(#[source] FetchInitialCampaignAmmPoolLiquidityPositionsError),
}

async fn activate_campaign(
    campaign: &mut ProcessableTargetedCampaign<ProcessableAmmPool>,
    amm_info: &AmmInfo,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
) -> Result<Vec<AmmPoolLiquidityPosition>, ActivateAmmPoolLiquidityCampaignError> {
    tracing::info!("Activating campaign");

    let campaign_activation_block = blocks_subgraph_client
        .fetch_block_at(campaign.from)
        .in_current_span()
        .await
        .map_err(ActivateAmmPoolLiquidityCampaignError::FetchActivationBlock)?;

    let pool_tick = amm_info
        .subgraph_client
        .fetch_pool_tick_at_block(campaign_activation_block.number, campaign.target.address)
        .in_current_span()
        .await
        .map_err(ActivateAmmPoolLiquidityCampaignError::FetchPoolTick)?;
    campaign.target.tick = pool_tick;

    let positions = amm_info
        .subgraph_client
        .fetch_initial_campaign_positions(campaign_activation_block.number, campaign.target.address)
        .in_current_span()
        .await
        .map_err(ActivateAmmPoolLiquidityCampaignError::FetchPositions)?;

    campaign.updated_at = Some(campaign.from);

    Ok(positions)
}

pub async fn process_kpi(
    db: Arc<Db>,
    chain_id: i32,
    pool_address: Address,
    distribution_period: DistributionPeriod,
    specification: Option<&Specification>,
) -> Result<ProcessedKpi, ReadDbError> {
    if let Some(kpi) = specification.and_then(|specification| specification.kpi.as_ref()) {
        let goal_reached_percentage = reached_goal_percentage(
            db.clone(),
            &kpi.goal,
            chain_id,
            pool_address,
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
    pool_address: Address,
    distribution_period: DistributionPeriod,
) -> Result<f64, ReadDbError> {
    Ok(match goal {
        KpiGoal::RangePoolTvl {
            lower_usd_target,
            upper_usd_target,
        } => {
            let average_tvl = db
                .get_average_amm_pool_tvl_in_range(
                    chain_id,
                    pool_address,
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
                db.expect_get_average_amm_pool_tvl_in_range()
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

            let campaign = ProcessableTargetedCampaign {
                id: B256::ZERO,
                from: $campaign_from,
                to: $campaign_to,
                target: ProcessableAmmPool {
                    address: pool_address,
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
                campaign.target.address,
                distribution_period,
                campaign.specification.as_ref(),
            )
            .await
            .unwrap();

            #[allow(unused_mut)]
            let mut updater = Box::new(
                <$processor_type>::new(
                    campaign,
                    distribution_period,
                    positions,
                    $campaign_staking_contracts,
                    processed_kpi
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
