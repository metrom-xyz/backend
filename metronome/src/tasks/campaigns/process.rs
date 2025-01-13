mod amm_pool_liquidity;
mod distribution_period;
mod distributor;
mod updates_processor;

use std::sync::Arc;

use alloy::primitives::B256;
use amm_pool_liquidity::{
    process_amm_pool_liquidity_campaign, ProcessAmmPoolLiquidityCampaignError,
};
use chrono::NaiveDateTime;
use futures::TryFutureExt;
use thiserror::Error;
use tokio::task::JoinSet;

use crate::db::campaigns::{ProcessableCampaignTarget, TargetedProcessableCampaign};
use crate::{
    amms_registry::AmmsRegistry, db::campaigns::GetProcessableCampaignsError,
    stablecoins_registry::StablecoinsRegistry, subgraph::BlocksSubgraphClient,
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[derive(Error, Debug)]
pub enum ProcessCampaignsError {
    #[error("Could not get prcoessable campaigns")]
    GetProcessableCampaigns(#[source] GetProcessableCampaignsError),
    #[error("Error while processing campaign {0}")]
    ProcessAmmPoolLiquidityCampaign(B256, #[source] ProcessAmmPoolLiquidityCampaignError),
}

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
    // TODO: use this when implementing liquity v2 campaign type processing
    _stablecoins_registry: Arc<StablecoinsRegistry>,
) -> Result<(), ProcessCampaignsError> {
    let processable_campaigns = db
        .get_processable_campaigns(chain_id, &to_timestamp)
        .await
        .map_err(ProcessCampaignsError::GetProcessableCampaigns)?;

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
        let campaign_id = campaign.id;
        join_set.spawn(match campaign.target {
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
                .map_err(move |err| {
                    ProcessCampaignsError::ProcessAmmPoolLiquidityCampaign(campaign_id, err)
                })
            }
        });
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
