mod updates_processor;

use std::{collections::HashMap, sync::Arc, time::Duration};

use chrono::NaiveDateTime;
use futures::TryFutureExt;
use metrom_commons::types::{BigDecimal, Blacklist, Bytes32, Campaign, Position, Whitelist};
use thiserror::Error;
use tokio::task::JoinSet;
use updates_processor::{CampaignUpdatesProcessor, PeriodRewardPercentageError};

use self::updates_processor::{
    FinalizeError, NewCampaignUpdatesProcessorError, ProcessUpdateError,
};
use crate::{
    db::{ReadDbError, WriteDbError},
    subgraph::{
        FetchBlockAtError, FetchInitialCampaignPositionsError, FetchPoolTickAtBlockError,
        FetchPoolUpdatesInRangeError,
    },
};

#[cfg_attr(test, mockall_double::double)]
use crate::{
    db::Db,
    subgraph::{AmmSubgraphClient, BlocksSubgraphClient},
};

#[derive(Error, Debug)]
pub enum ProcessCampaignsError {
    #[error("Could not get prcoessable campaigns")]
    GetProcessableCampaigns(#[source] ReadDbError),
    #[error("Error while processing campaign {0}")]
    ProcessCampaign(Bytes32, #[source] ProcessCampaignError),
}

#[tracing::instrument(
    skip_all,
    fields(timestamp = %to_timestamp)
)]
pub async fn process_campaigns(
    db: Db,
    stale_measurements_limit: Duration,
    min_position_value_usd: BigDecimal,
    min_update_value_usd: BigDecimal,
    to_timestamp: NaiveDateTime,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    amm_subgraph_clients: Arc<HashMap<String, Arc<AmmSubgraphClient>>>,
) -> Result<(), ProcessCampaignsError> {
    let processable_campaigns = db
        .get_processable_campaigns(&to_timestamp)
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
    for (campaign, amm, whitelist, blacklist) in processable_campaigns.into_iter() {
        let campaign_id = campaign.id;
        join_set.spawn(
            process_campaign(
                db.clone(),
                stale_measurements_limit,
                min_position_value_usd.clone(),
                min_update_value_usd.clone(),
                to_timestamp,
                campaign,
                amm,
                whitelist,
                blacklist,
                blocks_subgraph_client.clone(),
                amm_subgraph_clients.clone(),
            )
            .map_err(move |err| ProcessCampaignsError::ProcessCampaign(campaign_id, err)),
        );
    }

    while let Some(join_result) = join_set.join_next().await {
        match join_result {
            Err(err) => {
                tracing::error!(
                    error = ?err,
                    "An error occurred while joining a campaign processing task"
                );
            }
            Ok(task_result) => {
                if let Err(err) = task_result {
                    tracing::error!(
                        error = ?err,
                        "An error occurred in a campaign processing task"
                    );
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
    #[error("Could not get current updated at value for campaign")]
    UndefinedUpdatedAt,
    #[error("Could not fetch campaign rewards from the database")]
    FetchUpdates(#[source] FetchPoolUpdatesInRangeError),
    #[error("Could not process position update event")]
    NewCampaignUpdatesProcessor(#[source] NewCampaignUpdatesProcessorError),
    #[error("Could not process position update event")]
    ProcessUpdate(#[source] ProcessUpdateError),
    #[error("Could not get the updated campaign entities at the update range upper block")]
    FinalizeError(#[source] FinalizeError),
    #[error("Could not mark the update period as recoverable")]
    MarkPeriodAsRecoverableError(#[source] PeriodRewardPercentageError),
    #[error("Could not update the campaign in the database")]
    UpdateDatabase(#[source] WriteDbError),
}

#[tracing::instrument(skip_all, fields(to_timestamp = %to_timestamp, campaign_id = %campaign.id))]
#[allow(clippy::too_many_arguments)]
async fn process_campaign(
    db: Db,
    stale_measurements_limit: Duration,
    min_position_value_usd: BigDecimal,
    min_update_value_usd: BigDecimal,
    to_timestamp: NaiveDateTime,
    mut campaign: Campaign,
    amm: String,
    whitelist: Option<Whitelist>,
    blacklist: Option<Blacklist>,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    amm_subgraph_clients: Arc<HashMap<String, Arc<AmmSubgraphClient>>>,
) -> Result<(), ProcessCampaignError> {
    let amm_subgraph_client = amm_subgraph_clients
        .get(&amm)
        .ok_or(ProcessCampaignError::InvalidAmm(amm))?;

    let (pool_updates_from_timestamp, positions) = if campaign.updated_at.is_none() {
        activate_campaign(
            db.clone(),
            stale_measurements_limit,
            min_position_value_usd,
            &mut campaign,
            whitelist.as_ref(),
            blacklist.as_ref(),
            amm_subgraph_client.clone(),
            blocks_subgraph_client.clone(),
        )
        .await
        .map_err(ProcessCampaignError::ActivateCampaign)?
    } else {
        let positions = db
            .get_campaign_positions(&campaign)
            .await
            .map_err(ProcessCampaignError::GetPositions)?;

        let pool_updates_from_timestamp = campaign
            .updated_at
            .ok_or(ProcessCampaignError::UndefinedUpdatedAt)?;

        (pool_updates_from_timestamp, positions)
    };

    let rewards = db
        .get_campaign_rewards(&campaign)
        .await
        .map_err(ProcessCampaignError::FetchRewards)?;

    let update_to = to_timestamp.min(campaign.to);

    let campaign_pool_address = campaign.pool_address;
    let mut updates_processor = CampaignUpdatesProcessor::new(campaign, rewards, positions)
        .map_err(ProcessCampaignError::NewCampaignUpdatesProcessor)?;

    let (updated_campaign, updated_positions, reward_assignments) = match amm_subgraph_client
        .fetch_pool_updates_in_range(
            db.clone(),
            stale_measurements_limit,
            min_update_value_usd,
            campaign_pool_address,
            pool_updates_from_timestamp,
            update_to,
            whitelist.as_ref(),
            blacklist.as_ref(),
        )
        .await
    {
        Ok(updates) => {
            for update in updates.into_iter() {
                updates_processor
                    .process_update(update)
                    .map_err(ProcessCampaignError::ProcessUpdate)?;
            }

            updates_processor
                .finalize(update_to)
                .map_err(ProcessCampaignError::FinalizeError)?
        }
        Err(err) => match err {
            FetchPoolUpdatesInRangeError::NoTokenPrice => updates_processor
                .mark_period_as_recoverable(update_to)
                .map_err(ProcessCampaignError::MarkPeriodAsRecoverableError)?,
            _ => Err(ProcessCampaignError::FetchUpdates(err))?,
        },
    };

    db.save_processed_campaign(&updated_campaign, &updated_positions, &reward_assignments)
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
#[allow(clippy::too_many_arguments)]
async fn activate_campaign(
    db: Db,
    stale_measurements_limit: Duration,
    min_position_value_usd: BigDecimal,
    campaign: &mut Campaign,
    whitelist: Option<&Whitelist>,
    blacklist: Option<&Blacklist>,
    amm_subgraph_client: Arc<AmmSubgraphClient>,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
) -> Result<(NaiveDateTime, Vec<Position>), ActivateCampaignError> {
    tracing::info!("Activating campaign");

    let campaign_activation_block = blocks_subgraph_client
        .fetch_block_at(campaign.from)
        .await
        .map_err(ActivateCampaignError::FetchActivationBlock)?;

    let pool_tick = amm_subgraph_client
        .fetch_pool_tick_at_block(&campaign.pool_address, &campaign_activation_block.number)
        .await
        .map_err(ActivateCampaignError::FetchPoolTick)?;

    let positions = amm_subgraph_client
        .fetch_initial_campaign_positions(
            db,
            stale_measurements_limit,
            min_position_value_usd,
            campaign,
            &campaign_activation_block,
            whitelist,
            blacklist,
        )
        .await
        .map_err(ActivateCampaignError::FetchPositions)?;

    campaign.updated_at = Some(campaign.from);
    campaign.tick = Some(pool_tick);

    Ok((campaign_activation_block.timestamp, positions))
}
