mod update;

use std::{process::exit, sync::Arc};

use chrono::Utc;
use cron::Schedule;
use metrom_commons::clients::defillama::DefiLlamaClient;
use tokio::{sync::Mutex, task::JoinSet};
use tracing::Instrument;

use crate::{
    types::{MetromContract, MulticallContract, Signer, WhitelistedRewardToken},
    utils::should_process_schedule,
};

#[tracing::instrument(skip_all)]
pub async fn update_whitelisted_reward_tokens(
    multicall_contract: Arc<Mutex<MulticallContract>>,
    metrom_contract: Arc<MetromContract>,
    rates_updater_signer: Arc<Signer>,
    update_schedule: Schedule,
    whitelisted_reward_tokens: Arc<Vec<WhitelistedRewardToken>>,
    defillama_client: Arc<DefiLlamaClient>,
) {
    let mut next_update_time = match update_schedule.upcoming(Utc).next() {
        Some(res) => res.naive_utc(),
        None => {
            tracing::error!("Could not get upcoming update timestamp");
            exit(1);
        }
    };
    tracing::debug!(time = %next_update_time, "Next update time resolved");

    let mut join_set = JoinSet::new();
    loop {
        tracing::debug!("Waiting for next update time");
        match should_process_schedule(next_update_time, &update_schedule, true).await {
            Ok(Some(update_time)) => {
                tracing::debug!(
                    old = %next_update_time,
                    new = %update_time,
                    "Updating next update time"
                );
                next_update_time = update_time
            }
            Ok(None) => {
                tracing::warn!(
                    "No next update time was returned while polling schedule with wait until enabled"
                );
                continue;
            }
            Err(err) => {
                tracing::error!(error = ?err, "An error occurred while checking if the next update should be processed");
            }
        }

        tracing::debug!("Processing update");

        join_set.spawn(
            update::update(
                multicall_contract.clone(),
                metrom_contract.clone(),
                rates_updater_signer.clone(),
                whitelisted_reward_tokens.clone(),
                defillama_client.clone(),
            )
            .in_current_span(),
        );

        while let Some(join_result) = join_set.join_next().await {
            match join_result {
                Err(err) => {
                    tracing::error!(
                        error = ?err,
                        "An error occurred while joining an update task"
                    );
                }
                Ok(task_result) => {
                    if let Err(err) = task_result {
                        tracing::error!(error = ?err, "An error occurred in an update task");
                    }
                }
            };
        }
    }
}
