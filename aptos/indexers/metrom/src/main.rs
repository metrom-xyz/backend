use std::{collections::HashMap, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use metrom_aptos_indexer_sdk::{process, types::IndexerConfig};
use metrom_chain_adapter_client::ChainAdapterClient;
use tracing::Instrument;

use crate::{
    db::Db,
    events::{
        EventHandlerContext, accept_campaign_ownership::handle_accept_campaign_ownership,
        claim_reward::handle_claim_reward, create_points_campaign::handle_create_points_campaign,
        create_rewards_campaign::handle_create_rewards_campaign,
        distribute_reward::handle_distribute_reward, initialize::handle_initialize,
        whitelisted_tokens::handle_set_minimum_token_rate,
    },
    types::{Config, ContextData},
};

mod db;
mod events;
mod types;

const CHAIN_ADAPTER_TIMEOUT: Duration = Duration::from_secs(10);

#[tokio::main]
async fn main() -> Result<()> {
    metrom_commons::tracing::setup().expect("Could not setup tracing");
    let config: Config = metrom_commons::config::get().expect("Could not get service config");

    let db = Db::connect(
        config.db.connection_string.clone(),
        config.db.ca_certificate_path,
        config.db.pool_size,
    )
    .await
    .expect("Could not connect to the database");

    let mut indexer_configs = HashMap::new();
    for (chain_id, indexer_config) in config.indexers.into_iter() {
        let chain_adapter_client = ChainAdapterClient::new(
            chain_id,
            config.chain_adapter_url.clone(),
            CHAIN_ADAPTER_TIMEOUT,
        )
        .map(Arc::new)
        .with_context(|| {
            format!("Could not instantiate chain adapter client for chain with id {chain_id}")
        })?;

        indexer_configs.insert(
            chain_id,
            IndexerConfig {
                base: indexer_config.base,
                additional_context_data: Arc::new(ContextData {
                    metrom_address: indexer_config.additional_context_data.metrom_address.0,
                    chain_adapter_client,
                }),
            },
        );
    }

    process(
        db.clone(),
        config.health_check_port,
        indexer_configs,
        |context| async move {
            for transaction in context.transactions.iter() {
                for (i, event) in transaction.events.iter().enumerate() {
                    let event_type = event.type_str.clone();

                    let handler_context = EventHandlerContext {
                        db: context.db.clone(),
                        chain_id: context.chain_id,
                        chain_adapter_client: context.data.chain_adapter_client.clone(),
                        transaction,
                        event_index: i,
                        event,
                    };

                    if event_type == context.data.metrom_event("metrom::Initialize") {
                        handle_initialize(handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process initialize event")?;
                    } else if event_type
                        == context.data.metrom_event("metrom::CreateRewardsCampaign")
                    {
                        handle_create_rewards_campaign(handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process create rewards campaign event")?;
                    } else if event_type
                        == context.data.metrom_event("metrom::CreatePointsCampaign")
                    {
                        handle_create_points_campaign(handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process create points campaign event")?;
                    } else if event_type
                        == context
                            .data
                            .metrom_event("metrom::SetMinimumRewardTokenRate")
                    {
                        handle_set_minimum_token_rate(handler_context, true)
                            .in_current_span()
                            .await
                            .context("Could not process set minimum reward token rate event")?;
                    } else if event_type
                        == context.data.metrom_event("metrom::SetMinimumFeeTokenRate")
                    {
                        handle_set_minimum_token_rate(handler_context, false)
                            .in_current_span()
                            .await
                            .context("Could not process set minimum fee token rate event")?;
                    } else if event_type
                        == context.data.metrom_event("metrom::AcceptCampaignOwnership")
                    {
                        handle_accept_campaign_ownership(handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process accept campaign ownership event")?;
                    } else if event_type == context.data.metrom_event("metrom::ClaimReward") {
                        handle_claim_reward(handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process claim reward event")?;
                    } else if event_type == context.data.metrom_event("metrom::DistributeReward") {
                        handle_distribute_reward(handler_context)
                            .in_current_span()
                            .await
                            .context("Could not process distribute reward event")?;
                    }
                }
            }

            Ok(())
        },
    )
    .in_current_span()
    .await?;

    Ok(())
}
