mod updates_processor;

use std::{collections::HashMap, sync::Arc};

use alloy::primitives::B256;
use chrono::NaiveDateTime;
use futures::TryFutureExt;
use metrom_resolver_client::ResolverClient;
use thiserror::Error;
use tokio::task::JoinSet;
use updates_processor::{CampaignUpdatesProcessor, PeriodRewardPercentageError};

use self::updates_processor::{NewCampaignUpdatesProcessorError, ProcessUpdateError};
use crate::{
    db::{
        campaigns::{Position, ProcessableCampaign, SaveProcessedCampaignsError},
        ReadDbError,
    },
    subgraph::{
        AmmSubgraphClient, BlocksSubgraphClient, FetchBlockAtError,
        FetchInitialCampaignPositionsError, FetchPoolTickAtBlockError,
        FetchPoolUpdatesInRangeError,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

#[derive(Error, Debug)]
pub enum ProcessCampaignsError {
    #[error("Could not get prcoessable campaigns")]
    GetProcessableCampaigns(#[source] ReadDbError),
    #[error("Error while processing campaign {0}")]
    ProcessCampaign(B256, #[source] ProcessCampaignError),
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
    amm_subgraph_clients: Arc<HashMap<String, Arc<AmmSubgraphClient>>>,
    resolver: Arc<ResolverClient>,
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
        join_set.spawn(
            process_campaign(
                chain_id,
                db.clone(),
                to_timestamp,
                campaign,
                blocks_subgraph_client.clone(),
                amm_subgraph_clients.clone(),
                resolver.clone(),
            )
            .map_err(move |err| ProcessCampaignsError::ProcessCampaign(campaign_id, err)),
        );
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
pub enum ProcessCampaignError {
    #[error("Could not resolve AMM subgraph client, invalid AMM {0}")]
    InvalidAmm(String),
    #[error("Could not activate campaign")]
    ActivateCampaign(#[source] ActivateCampaignError),
    #[error("Could not get positions from database")]
    GetPositions(#[source] ReadDbError),
    #[error("Could not fetch campaign rewards from the database")]
    FetchRewards(#[source] ReadDbError),
    #[error("Could not fetch campaign rewards from the database")]
    FetchUpdates(#[source] FetchPoolUpdatesInRangeError),
    #[error("Could not process position update event")]
    NewCampaignUpdatesProcessor(#[source] NewCampaignUpdatesProcessorError),
    #[error("Could not process position update event")]
    ProcessUpdate(#[source] ProcessUpdateError),
    #[error("Could not get the updated campaign entities at the update range upper block")]
    FinalizeError(#[source] PeriodRewardPercentageError),
    #[error("Could not update the campaign in the database")]
    UpdateDatabase(#[source] SaveProcessedCampaignsError),
}

#[tracing::instrument(skip_all, fields(to_timestamp = %to_timestamp, campaign_id = %campaign.id))]
#[allow(clippy::too_many_arguments)]
async fn process_campaign(
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    mut campaign: ProcessableCampaign,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    amm_subgraph_clients: Arc<HashMap<String, Arc<AmmSubgraphClient>>>,
    resolver: Arc<ResolverClient>,
) -> Result<(), ProcessCampaignError> {
    let amm_subgraph_client = amm_subgraph_clients
        .get(&campaign.amm)
        .ok_or(ProcessCampaignError::InvalidAmm(campaign.amm.clone()))?;

    let (pool_updates_from_timestamp, positions) = if let Some(updated_at) = campaign.updated_at {
        (
            updated_at,
            db.get_campaign_positions(chain_id, campaign.id)
                .await
                .map_err(ProcessCampaignError::GetPositions)?,
        )
    } else {
        activate_campaign(
            &mut campaign,
            amm_subgraph_client.clone(),
            blocks_subgraph_client.clone(),
        )
        .await
        .map_err(ProcessCampaignError::ActivateCampaign)?
    };

    let update_to = to_timestamp.min(campaign.to);

    if pool_updates_from_timestamp == update_to {
        tracing::info!("Empty range for campaign, skipping processing cycle");
        return Ok(());
    }

    let rewards = db
        .get_campaign_rewards(chain_id, campaign.id)
        .await
        .map_err(ProcessCampaignError::FetchRewards)?;

    let campaign_pool_address = campaign.pool_address;
    let campaign_whitelist = campaign
        .specification
        .as_ref()
        .and_then(|spec| spec.whitelist.clone())
        .clone();
    let campaign_blacklist = campaign
        .specification
        .as_ref()
        .and_then(|spec| spec.blacklist.clone())
        .clone();

    let mut updates_processor = CampaignUpdatesProcessor::new(
        chain_id,
        resolver.clone(),
        campaign,
        rewards,
        positions,
        update_to,
    )
    .await
    .map_err(ProcessCampaignError::NewCampaignUpdatesProcessor)?;

    let updates = amm_subgraph_client
        .fetch_pool_updates_in_range(
            campaign_pool_address,
            pool_updates_from_timestamp,
            update_to,
            campaign_whitelist,
            campaign_blacklist,
        )
        .await
        .map_err(ProcessCampaignError::FetchUpdates)?;

    for update in updates.into_iter() {
        updates_processor
            .process_update(update)
            .map_err(ProcessCampaignError::ProcessUpdate)?;
    }

    let (updated_campaign, updated_positions, reward_assignments) = updates_processor
        .finalize()
        .map_err(ProcessCampaignError::FinalizeError)?;

    db.save_processed_campaign(
        chain_id,
        updated_campaign,
        reward_assignments,
        updated_positions,
    )
    .await
    .map_err(ProcessCampaignError::UpdateDatabase)
}

#[derive(Error, Debug)]
#[allow(clippy::enum_variant_names)]
pub enum ActivateCampaignError {
    #[error("Could not fetch campaign's activation block")]
    FetchActivationBlock(#[source] FetchBlockAtError),
    #[error("Could not fetch campaign pool's tick at activation block")]
    FetchPoolTick(#[source] FetchPoolTickAtBlockError),
    #[error("Could not fetch campaign positions at activation block")]
    FetchPositions(#[source] FetchInitialCampaignPositionsError),
}

#[tracing::instrument(skip_all, fields(campaign_id = %campaign.id))]
async fn activate_campaign(
    campaign: &mut ProcessableCampaign,
    amm_subgraph_client: Arc<AmmSubgraphClient>,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
) -> Result<(NaiveDateTime, Vec<Position>), ActivateCampaignError> {
    tracing::info!("Activating campaign");

    let campaign_activation_block = blocks_subgraph_client
        .fetch_block_at(campaign.from)
        .await
        .map_err(ActivateCampaignError::FetchActivationBlock)?;

    let pool_tick = amm_subgraph_client
        .fetch_pool_tick_at_block(campaign.pool_address, campaign_activation_block.number)
        .await
        .map_err(ActivateCampaignError::FetchPoolTick)?;

    let positions = amm_subgraph_client
        .fetch_initial_campaign_positions(
            campaign_activation_block.number,
            campaign.pool_address,
            campaign
                .specification
                .as_ref()
                .and_then(|spec| spec.whitelist.as_ref()),
            campaign
                .specification
                .as_ref()
                .and_then(|spec| spec.blacklist.as_ref()),
        )
        .await
        .map_err(ActivateCampaignError::FetchPositions)?;

    campaign.updated_at = Some(campaign.from);
    campaign.tick = Some(pool_tick);

    Ok((campaign_activation_block.timestamp, positions))
}
