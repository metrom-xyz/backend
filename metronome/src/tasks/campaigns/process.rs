mod amm_pool_liquidity;
mod distribution_period;
mod distributor;
mod liquity_v2;
mod updates_processor;

use std::sync::Arc;

use alloy::primitives::B256;
use amm_pool_liquidity::{
    process_amm_pool_liquidity_campaign, ProcessAmmPoolLiquidityCampaignError,
};
use chrono::NaiveDateTime;
use liquity_v2::{
    collateral::{process_liquity_v2_collateral_campaign, ProcessLiquityV2CollateralCampaignError},
    debt::{process_liquity_v2_debt_campaign, ProcessLiquityV2DebtCampaignError},
    stability_pool::{
        process_liquity_v2_stability_pool_campaign, ProcessLiquityV2StabilityPoolCampaignError,
    },
};
use thiserror::Error;
use tokio::task::JoinSet;

use crate::db::campaigns::{
    ProcessableCampaign, ProcessableCampaignTarget, TargetedProcessableCampaign,
};
use crate::{
    amms_registry::AmmsRegistry, db::campaigns::GetProcessableCampaignsError,
    liquity_v2s_registry::LiquityV2sRegistry, subgraph::BlocksSubgraphClient,
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[tracing::instrument(
    skip_all,
    fields(timestamp = %to_timestamp)
)]
pub async fn process_campaigns(
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    amms_registry: Arc<AmmsRegistry>,
    liquity_v2s_registry: Arc<LiquityV2sRegistry>,
) -> Result<(), GetProcessableCampaignsError> {
    let processable_campaigns = db
        .get_processable_campaigns(chain_id, &to_timestamp)
        .await?;

    if !processable_campaigns.is_empty() {
        tracing::info!(
            "{} campaign(s) are in an processable state",
            processable_campaigns.len()
        );
    } else {
        tracing::info!("No processable campaigns found, returning early");
        return Ok(());
    }

    let mut join_set = JoinSet::new();
    for campaign in processable_campaigns.into_iter() {
        join_set.spawn(process_campaign(
            chain_id,
            db.clone(),
            to_timestamp,
            campaign,
            blocks_subgraph_client.clone(),
            amms_registry.clone(),
            liquity_v2s_registry.clone(),
        ));
    }

    while let Some(join_result) = join_set.join_next().await {
        match join_result {
            Err(err) => {
                tracing::error!(
                    "An error occurred while joining a campaign processing task: {err:?}"
                );
            }
            Ok(task_result) => {
                if let Err(err) = task_result {
                    tracing::error!("An error occurred in a campaign processing task: {err:?}");
                }
            }
        };
    }

    Ok(())
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum ProcessCampaignError {
    #[error("Error while processing AMM pool liquidity campaign {0}")]
    AmmPoolLiquidityCampaign(B256, #[source] ProcessAmmPoolLiquidityCampaignError),
    #[error("Error while processing Liquity V2 debt campaign {0}")]
    LiquityV2DebtCampaign(B256, #[source] ProcessLiquityV2DebtCampaignError),
    #[error("Error while processing Liquity V2 debt campaign {0}")]
    LiquityV2CollateralCampaign(B256, #[source] ProcessLiquityV2CollateralCampaignError),
    #[error("Error while processing Liquity V2 stability pool campaign {0}")]
    LiquityV2StabilityPoolCampaign(B256, #[source] ProcessLiquityV2StabilityPoolCampaignError),
}

pub async fn process_campaign(
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    campaign: ProcessableCampaign,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    amms_registry: Arc<AmmsRegistry>,
    liquity_v2s_registry: Arc<LiquityV2sRegistry>,
) -> Result<(), ProcessCampaignError> {
    let campaign_id = campaign.id;

    match campaign.target {
        ProcessableCampaignTarget::AmmPoolLiquidity(amm_pool) => {
            process_amm_pool_liquidity_campaign(
                chain_id,
                db.clone(),
                to_timestamp,
                TargetedProcessableCampaign {
                    id: campaign.id,
                    from: campaign.from,
                    to: campaign.to,
                    target: amm_pool,
                    specification: campaign.specification,
                    updated_at: campaign.updated_at,
                    distributables: campaign.distributables,
                },
                blocks_subgraph_client.clone(),
                amms_registry.clone(),
            )
            .await
            .map_err(move |err| ProcessCampaignError::AmmPoolLiquidityCampaign(campaign_id, err))
        }
        ProcessableCampaignTarget::LiquityV2Debt(brand) => process_liquity_v2_debt_campaign(
            chain_id,
            db.clone(),
            to_timestamp,
            TargetedProcessableCampaign {
                id: campaign.id,
                from: campaign.from,
                to: campaign.to,
                target: brand,
                specification: campaign.specification,
                updated_at: campaign.updated_at,
                distributables: campaign.distributables,
            },
            blocks_subgraph_client.clone(),
            liquity_v2s_registry.clone(),
        )
        .await
        .map_err(move |err| ProcessCampaignError::LiquityV2DebtCampaign(campaign_id, err)),
        ProcessableCampaignTarget::LiquityV2Collateral(brand) => {
            process_liquity_v2_collateral_campaign(
                chain_id,
                db.clone(),
                to_timestamp,
                TargetedProcessableCampaign {
                    id: campaign.id,
                    from: campaign.from,
                    to: campaign.to,
                    target: brand,
                    specification: campaign.specification,
                    updated_at: campaign.updated_at,
                    distributables: campaign.distributables,
                },
                blocks_subgraph_client.clone(),
                liquity_v2s_registry.clone(),
            )
            .await
            .map_err(move |err| ProcessCampaignError::LiquityV2CollateralCampaign(campaign_id, err))
        }
        ProcessableCampaignTarget::LiquityV2StabilityPool(brand) => {
            process_liquity_v2_stability_pool_campaign(
                chain_id,
                db.clone(),
                to_timestamp,
                TargetedProcessableCampaign {
                    id: campaign.id,
                    from: campaign.from,
                    to: campaign.to,
                    target: brand,
                    specification: campaign.specification,
                    updated_at: campaign.updated_at,
                    distributables: campaign.distributables,
                },
                blocks_subgraph_client.clone(),
                liquity_v2s_registry.clone(),
            )
            .await
            .map_err(move |err| {
                ProcessCampaignError::LiquityV2StabilityPoolCampaign(campaign_id, err)
            })
        }
    }
}
