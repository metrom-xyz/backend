mod aave_v3;
mod amm_pool_liquidity;
mod distribution_period;
mod distributor;
mod empty;
mod gmx_v1_liquidity;
mod liquity_v2;
mod updates_processor;

use std::sync::Arc;

use amm_pool_liquidity::process_amm_pool_liquidity_campaign;
use anyhow::Context;
use chrono::NaiveDateTime;
use gmx_v1_liquidity::process_gmx_v1_liquidity_campaign;
use liquity_v2::{
    debt::process_liquity_v2_debt_campaign,
    stability_pool::process_liquity_v2_stability_pool_campaign,
};
use metrom_commons::types::{
    address::Address, chain_type::ChainType, specification::Specification,
};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_resolver_client::ResolverClient;
use tokio::task::JoinSet;
use tracing::Instrument;

use crate::{
    tasks::campaigns::process::{
        aave_v3::{
            borrow::process_aave_v3_borrow_campaign,
            bridge_and_supply::process_aave_v3_bridge_and_supply_campaign,
            net_supply::process_aave_v3_net_supply_campaign,
            supply::process_aave_v3_supply_campaign,
        },
        empty::process_empty_campaign,
    },
    types::campaigns::{ProcessableCampaign, ProcessableTarget, ProcessableTargetedCampaign},
};

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;

pub async fn process_campaigns(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    resolver: Arc<ResolverClient>,
    data_sources: Arc<DataSourcesRegistry>,
) -> anyhow::Result<()> {
    let processable_campaigns = db
        .get_processable_campaigns(chain_type, chain_id, &to_timestamp)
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
                chain_type,
                chain_id,
                db.clone(),
                to_timestamp,
                campaign,
                resolver.clone(),
                data_sources.clone(),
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
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    campaign: ProcessableCampaign,
    resolver_client: Arc<ResolverClient>,
    data_sources_registry: Arc<DataSourcesRegistry>,
) -> anyhow::Result<()> {
    match campaign.target {
        ProcessableTarget::AmmPoolLiquidity(amm_pool) => process_amm_pool_liquidity_campaign(
            chain_type,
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
            data_sources_registry.clone(),
        )
        .in_current_span()
        .await
        .with_context(|| {
            format!(
                "Could not process AMM pool liquidity campaign with id {}",
                campaign.id
            )
        }),
        ProcessableTarget::LiquityV2Debt(target) => {
            let data_source =
                data_sources_registry.try_get_liquity_v2(chain_type, chain_id, &target.brand)?;
            process_liquity_v2_debt_campaign(
                chain_type,
                chain_id,
                db.clone(),
                to_timestamp,
                ProcessableTargetedCampaign {
                    id: campaign.id,
                    from: campaign.from,
                    to: campaign.to,
                    target,
                    specification: campaign.specification,
                    updated_at: campaign.updated_at,
                    distributables: campaign.distributables,
                },
                resolver_client.clone(),
                data_source,
                None,
                None,
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not process Liquity v2 campaign with id {}",
                    campaign.id,
                )
            })
        }
        ProcessableTarget::LiquityV2StabilityPool(target) => {
            let data_source =
                data_sources_registry.try_get_liquity_v2(chain_type, chain_id, &target.brand)?;
            process_liquity_v2_stability_pool_campaign(
                chain_type,
                chain_id,
                db.clone(),
                to_timestamp,
                ProcessableTargetedCampaign {
                    id: campaign.id,
                    from: campaign.from,
                    to: campaign.to,
                    target,
                    specification: campaign.specification,
                    updated_at: campaign.updated_at,
                    distributables: campaign.distributables,
                },
                resolver_client.clone(),
                data_source,
                None,
                None,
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
        ProcessableTarget::GmxV1Liquidity(target) => {
            let data_source =
                data_sources_registry.try_get_gmx_v1(chain_type, chain_id, &target.brand)?;
            process_gmx_v1_liquidity_campaign(
                chain_type,
                chain_id,
                db.clone(),
                to_timestamp,
                ProcessableTargetedCampaign {
                    id: campaign.id,
                    from: campaign.from,
                    to: campaign.to,
                    target,
                    specification: campaign.specification,
                    updated_at: campaign.updated_at,
                    distributables: campaign.distributables,
                },
                resolver_client.clone(),
                data_source,
                None,
                None,
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not process GMX v1 liquidity campaign with id {}",
                    campaign.id,
                )
            })
        }
        ProcessableTarget::Empty => process_empty_campaign(
            chain_type,
            chain_id,
            db.clone(),
            to_timestamp,
            ProcessableTargetedCampaign {
                id: campaign.id,
                from: campaign.from,
                to: campaign.to,
                target: (),
                specification: campaign.specification,
                updated_at: campaign.updated_at,
                distributables: campaign.distributables,
            },
        )
        .await
        .with_context(|| format!("Could not process empty campaign with id {}", campaign.id)),
        ProcessableTarget::AaveV3Supply(target) => {
            let data_source =
                data_sources_registry.try_get_aave_v3(chain_type, chain_id, &target.brand)?;
            process_aave_v3_supply_campaign(
                chain_type,
                chain_id,
                db.clone(),
                to_timestamp,
                ProcessableTargetedCampaign {
                    id: campaign.id,
                    from: campaign.from,
                    to: campaign.to,
                    target,
                    specification: campaign.specification,
                    updated_at: campaign.updated_at,
                    distributables: campaign.distributables,
                },
                resolver_client.clone(),
                data_source,
                None,
                None,
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not process Aave v3 supply campaign with id {}",
                    campaign.id,
                )
            })
        }
        ProcessableTarget::AaveV3Borrow(target) => {
            let data_source =
                data_sources_registry.try_get_aave_v3(chain_type, chain_id, &target.brand)?;
            process_aave_v3_borrow_campaign(
                chain_type,
                chain_id,
                db.clone(),
                to_timestamp,
                ProcessableTargetedCampaign {
                    id: campaign.id,
                    from: campaign.from,
                    to: campaign.to,
                    target,
                    specification: campaign.specification,
                    updated_at: campaign.updated_at,
                    distributables: campaign.distributables,
                },
                resolver_client.clone(),
                data_source,
                None,
                None,
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not process Aave v3 borrow campaign with id {}",
                    campaign.id,
                )
            })
        }
        ProcessableTarget::AaveV3NetSupply(target) => {
            let data_source =
                data_sources_registry.try_get_aave_v3(chain_type, chain_id, &target.brand)?;
            process_aave_v3_net_supply_campaign(
                chain_type,
                chain_id,
                db.clone(),
                to_timestamp,
                ProcessableTargetedCampaign {
                    id: campaign.id,
                    from: campaign.from,
                    to: campaign.to,
                    target,
                    specification: campaign.specification,
                    updated_at: campaign.updated_at,
                    distributables: campaign.distributables,
                },
                resolver_client.clone(),
                data_source,
                None,
                None,
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not process Aave v3 net supply campaign with id {}",
                    campaign.id,
                )
            })
        }
        ProcessableTarget::AaveV3BridgeAndSupply(target) => {
            let bridge_data_source =
                data_sources_registry.try_get_bridge(chain_type, chain_id, &target.bridge_brand)?;
            let aave_v3_data_source = data_sources_registry.try_get_aave_v3(
                chain_type,
                chain_id,
                &target.aave_v3_brand,
            )?;
            process_aave_v3_bridge_and_supply_campaign(
                chain_type,
                chain_id,
                db.clone(),
                to_timestamp,
                ProcessableTargetedCampaign {
                    id: campaign.id,
                    from: campaign.from,
                    to: campaign.to,
                    target,
                    specification: campaign.specification,
                    updated_at: campaign.updated_at,
                    distributables: campaign.distributables,
                },
                resolver_client.clone(),
                bridge_data_source,
                aave_v3_data_source,
                None,
                None,
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not process Aave v3 bridge and supply campaign with id {}",
                    campaign.id,
                )
            })
        }
    }
}

pub struct ProcessedWhitelistAndBlacklist {
    whitelist: Option<Vec<Address>>,
    blacklist: Option<Vec<Address>>,
}

fn process_whitelist_and_blacklist(
    specification: Option<&Specification>,
    additional_whitelist_items: Option<Vec<Address>>,
    additional_blacklist_items: Option<Vec<Address>>,
) -> ProcessedWhitelistAndBlacklist {
    let mut whitelist = vec![];
    let mut blacklist = vec![];

    if let Some(items) = additional_whitelist_items {
        whitelist.extend(items);
    }

    if let Some(items) = additional_blacklist_items {
        blacklist.extend(items);
    }

    if let Some(specification) = specification {
        if let Some(ref items) = specification.whitelist {
            whitelist.extend(items.iter().copied());
        }

        if let Some(ref items) = specification.blacklist {
            blacklist.extend(items.iter().copied());
        }
    }

    ProcessedWhitelistAndBlacklist {
        whitelist: if whitelist.is_empty() {
            None
        } else {
            Some(whitelist)
        },
        blacklist: if blacklist.is_empty() {
            None
        } else {
            Some(blacklist)
        },
    }
}
