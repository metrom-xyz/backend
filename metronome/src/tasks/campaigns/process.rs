mod amm_pool_liquidity;
mod amped_liquidity;
mod distribution_period;
mod distributor;
mod liquity_v2;
mod updates_processor;

use std::sync::Arc;

use amm_pool_liquidity::process_amm_pool_liquidity_campaign;
use amped_liquidity::process_amped_liquidity_campaign;
use anyhow::Context;
use chrono::NaiveDateTime;
use liquity_v2::{
    debt::process_liquity_v2_debt_campaign,
    stability_pool::process_liquity_v2_stability_pool_campaign,
};
use metrom_resolver_client::ResolverClient;
use tokio::task::JoinSet;
use tracing::Instrument;

use crate::{
    protocols_subgraph_registry::ProtocolsSubgraphRegistry,
    types::campaigns::{ProcessableCampaign, ProcessableTarget, ProcessableTargetedCampaign},
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

pub async fn process_campaigns(
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    resolver_client: Arc<ResolverClient>,
    protocols_sugbraph_registry: Arc<ProtocolsSubgraphRegistry>,
) -> anyhow::Result<()> {
    let processable_campaigns = db
        .get_processable_campaigns(chain_id, &to_timestamp)
        .in_current_span()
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
        join_set.spawn(
            process_campaign(
                chain_id,
                db.clone(),
                to_timestamp,
                campaign,
                resolver_client.clone(),
                protocols_sugbraph_registry.clone(),
            )
            .in_current_span(),
        );
    }

    while let Some(join_result) = join_set.join_next().in_current_span().await {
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

pub async fn process_campaign(
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    campaign: ProcessableCampaign,
    resolver_client: Arc<ResolverClient>,
    protocols_subgraph_registry: Arc<ProtocolsSubgraphRegistry>,
) -> anyhow::Result<()> {
    match campaign.target {
        ProcessableTarget::AmmPoolLiquidity(amm_pool) => process_amm_pool_liquidity_campaign(
            chain_id,
            db.clone(),
            to_timestamp,
            ProcessableTargetedCampaign {
                id: campaign.id,
                from: campaign.from,
                to: campaign.to,
                target: amm_pool,
                specification: campaign.specification,
                updated_at: campaign.updated_at,
                distributables: campaign.distributables,
            },
            resolver_client.clone(),
            protocols_subgraph_registry.clone(),
        )
        .in_current_span()
        .await
        .with_context(|| {
            format!(
                "Could not process AMM pool liquidity campaign with id {}",
                campaign.id
            )
        }),
        ProcessableTarget::LiquityV2Debt(brand) => process_liquity_v2_debt_campaign(
            chain_id,
            db.clone(),
            to_timestamp,
            ProcessableTargetedCampaign {
                id: campaign.id,
                from: campaign.from,
                to: campaign.to,
                target: brand,
                specification: campaign.specification,
                updated_at: campaign.updated_at,
                distributables: campaign.distributables,
            },
            resolver_client.clone(),
            protocols_subgraph_registry.clone(),
        )
        .in_current_span()
        .await
        .with_context(|| {
            format!(
                "Could not process Liquity v2 campaign with id {}",
                campaign.id,
            )
        }),
        ProcessableTarget::LiquityV2StabilityPool(brand) => {
            process_liquity_v2_stability_pool_campaign(
                chain_id,
                db.clone(),
                to_timestamp,
                ProcessableTargetedCampaign {
                    id: campaign.id,
                    from: campaign.from,
                    to: campaign.to,
                    target: brand,
                    specification: campaign.specification,
                    updated_at: campaign.updated_at,
                    distributables: campaign.distributables,
                },
                resolver_client.clone(),
                protocols_subgraph_registry.clone(),
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not process Liquidity v2 stability pool campaign with id {}",
                    campaign.id,
                )
            })
        }
        ProcessableTarget::AmpedLiquidity(collateral_address) => process_amped_liquidity_campaign(
            chain_id,
            db.clone(),
            to_timestamp,
            ProcessableTargetedCampaign {
                id: campaign.id,
                from: campaign.from,
                to: campaign.to,
                target: collateral_address,
                specification: campaign.specification,
                updated_at: campaign.updated_at,
                distributables: campaign.distributables,
            },
            resolver_client.clone(),
            protocols_subgraph_registry.clone(),
        )
        .in_current_span()
        .await
        .with_context(|| {
            format!(
                "Could not process Amped liquidity campaign with id {}",
                campaign.id,
            )
        }),
    }
}
