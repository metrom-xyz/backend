mod aave_v3;
mod amm_pool_liquidity;
mod distributor;
mod empty;
mod erc4626_vault;
mod fungible_asset_updates_processor;
mod gmx_v1_liquidity;
mod hold_fungible_asset;
mod liquity_v2;
mod odyssey;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use alloy::primitives::B256;
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::{
    constants::U256_1_000_000,
    get_nested, nested_entry_or_default,
    types::{
        ByChainTypeAndId, address::Address, campaign_target::CampaignTarget, chain_type::ChainType,
        specification::Specification,
    },
    utils::humanize_u256,
};
use metrom_data_sources::{registry::DataSourcesRegistry, traits::DataSource};
use metrom_resolver_client::{CampaignAprDataSelector, ResolverClient};
use tokio::task::JoinSet;
use tracing::Instrument;

use crate::{
    db::campaigns::process::KindFilter,
    types::campaigns::{
        CampaignProcessor, DistributionPeriod, FixedAprData, ProcessCampaignContext,
        ProcessableBundle,
    },
    utils::{checked_mul_div, get_elapsed_seconds},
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
    kind_filter: Option<KindFilter>,
) -> anyhow::Result<()> {
    let processable_bundles = db
        .get_processable_bundles(chain_type, chain_id, &to_timestamp, kind_filter)
        .await?;

    if !processable_bundles.is_empty() {
        tracing::info!(
            "{} campaign(s) are in an processable state",
            processable_bundles.len()
        );
    } else {
        tracing::info!("No processable campaigns found, returning early");
        return Ok(());
    }

    // fetch required data for any fixed reward campaign
    let mut apr_data_selector: ByChainTypeAndId<HashMap<B256, CampaignAprDataSelector>> =
        HashMap::new();
    for bundle in &processable_bundles {
        if bundle.campaign.is_fixed_apr() {
            nested_entry_or_default!(apr_data_selector, chain_type, chain_id).insert(
                bundle.campaign.id,
                CampaignAprDataSelector {
                    from: bundle.campaign.from,
                    to: bundle.campaign.to,
                    distributables: bundle.campaign.distributables.clone(),
                    target: bundle.target.clone(),
                    specification: bundle.campaign.specification.clone(),
                },
            );
        }
    }

    let apr_data = match resolver.resolve_apr_data(apr_data_selector).await {
        Ok(resolved) => resolved,
        Err(err) => {
            tracing::error!(
                "Could not resolve APR data required to process fixed APR campaigns, skipping processing them: {err:?}"
            );
            HashMap::new()
        }
    };

    let mut join_set = JoinSet::new();
    for bundle in processable_bundles {
        let fixed_apr_data = if bundle.campaign.is_fixed_apr() {
            if let Some(apr_data) = get_nested!(apr_data, chain_type, chain_id)
                && let Some(campaign_apr_data) =
                    get_nested!(apr_data.by_campaign, bundle.campaign.id)
            {
                let mut total_rewards_usd_value = 0.0;
                let mut remaining_rewards_usd_value = 0.0;
                for distributable in &bundle.campaign.distributables {
                    if let Some(data) =
                        get_nested!(apr_data.distributable_datas, distributable.asset)
                    {
                        total_rewards_usd_value +=
                            humanize_u256(distributable.amount, data.decimals as u8)?
                                * data.usd_price;
                        remaining_rewards_usd_value +=
                            humanize_u256(distributable.remaining, data.decimals as u8)?
                                * data.usd_price;
                    } else {
                        tracing::warn!(
                            "Missing USD price for asset {} while building fixed APR data, skipping processing of campaign with id {} in chain with type {} and id {}",
                            distributable.asset,
                            chain_type,
                            chain_id,
                            bundle.campaign.id
                        );
                        continue;
                    }
                }

                Some(FixedAprData {
                    usd_tvl: campaign_apr_data.apr_adjusted_usd_tvl,
                    total_rewards_usd_value,
                    remaining_rewards_usd_value,
                })
            } else {
                tracing::error!(
                    "Could not process fixed APR campaign with id {} in chain with type {} and id {}: no APR data resolved",
                    bundle.campaign.id,
                    chain_type,
                    chain_id
                );
                continue;
            }
        } else {
            None
        };

        join_set.spawn(
            process_bundle(
                chain_type,
                chain_id,
                db.clone(),
                to_timestamp,
                bundle,
                resolver.clone(),
                data_sources.clone(),
                fixed_apr_data,
            )
            .in_current_span(),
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

#[allow(clippy::too_many_arguments)]
pub async fn process_bundle(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    bundle: ProcessableBundle,
    resolver_client: Arc<ResolverClient>,
    data_sources_registry: Arc<DataSourcesRegistry>,
    fixed_apr_data: Option<FixedAprData>,
) -> anyhow::Result<()> {
    let ProcessableBundle { campaign, target } = bundle;

    let distribution_period = process_distribution_period(
        campaign.from,
        campaign.to,
        campaign.updated_at,
        to_timestamp,
    )?;

    if distribution_period.duration.is_zero() {
        tracing::warn!(
            "Empty distribution range for campaign with id {}, skipping processing cycle",
            campaign.id
        );
        return Ok(());
    }

    let campaign_id = campaign.id;

    let context = ProcessCampaignContext {
        chain_type,
        chain_id,
        distribution_period,
        campaign,
        db: db.clone(),
        resolver_client,
        data_sources_registry,
        fixed_apr_data,
        additional_whitelist: None,
        additional_blacklist: None,
    };

    let processed_bundle = match target {
        CampaignTarget::AmmPoolLiquidity(target) => target.process(context).await,
        CampaignTarget::LiquityV2Debt(target) => target.process(context).await,
        CampaignTarget::LiquityV2StabilityPool(target) => target.process(context).await,
        CampaignTarget::GmxV1Liquidity(target) => target.process(context).await,
        CampaignTarget::Empty(target) => target.process(context).await,
        CampaignTarget::AaveV3Supply(target) => target.process(context).await,
        CampaignTarget::AaveV3Borrow(target) => target.process(context).await,
        CampaignTarget::AaveV3NetSupply(target) => target.process(context).await,
        CampaignTarget::HoldFungibleAsset(target) => target.process(context).await,
        CampaignTarget::Odyssey(target) => target.process(context).await,
        CampaignTarget::Erc4626Vault(target) => target.process(context).await,
    }
    .with_context(|| format!("Could not process campaign with id {campaign_id}"))?;

    db.save_processed_bundle(chain_type, chain_id, processed_bundle)
        .await
        .with_context(|| {
            format!("Could not store processed bundle for campaign with id {campaign_id}")
        })
}

pub fn process_distribution_period(
    from: NaiveDateTime,
    to: NaiveDateTime,
    updated_at: Option<NaiveDateTime>,
    updating_to: NaiveDateTime,
) -> anyhow::Result<DistributionPeriod> {
    let campaign_duration = get_elapsed_seconds(from, to).with_context(|| {
        format!("Could not compute elapsed seconds between from {from} and to {to}")
    })?;

    let (needs_initialization, from) = if let Some(updated_at) = updated_at {
        (false, updated_at)
    } else {
        (true, from)
    };
    let updating_to = updating_to.min(to);
    let update_period_duration = get_elapsed_seconds(from, updating_to).with_context(|| {
        format!(
            "Could not compute elapsed seconds between from {from} and updating to {updating_to}"
        )
    })?;

    Ok(DistributionPeriod {
        needs_initialization,
        from,
        to: updating_to,
        duration: update_period_duration,
        distributable_percentage: checked_mul_div(
            update_period_duration,
            U256_1_000_000,
            campaign_duration,
        )
        .context("Could not calculate distributable percentage in period")?,
    })
}

async fn enforce_data_source_ready(
    data_source: &dyn DataSource,
    to_timestamp: NaiveDateTime,
    r#type: &str,
    brand: &String,
) -> anyhow::Result<()> {
    if !data_source.ready(to_timestamp).await.with_context(|| {
        format!("Could not determine ready state for {type} data source for brand {brand}")
    })? {
        anyhow::bail!("{type} data source for brand {brand} is not ready",);
    }

    Ok(())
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

const ADDRESS_CLASSIFICATION_CHUNK_SIZE: usize = 100;

/// Classify the given addresses and return the subset that is allowed to earn
/// rewards: EOAs and multisigs. Contracts that aren't multisigs are filtered
/// out. The resolver caches classifications, so the warm-path cost is a single
/// DB read per call.
pub async fn classify_eoas_and_multisigs(
    addresses: HashSet<Address>,
    resolver_client: &ResolverClient,
    chain_type: ChainType,
    chain_id: i32,
) -> anyhow::Result<HashSet<Address>> {
    if addresses.is_empty() {
        return Ok(HashSet::new());
    }

    let mut allowed: HashSet<Address> = addresses.clone();
    let addresses: Vec<Address> = addresses.into_iter().collect();
    for chunk in addresses.chunks(ADDRESS_CLASSIFICATION_CHUNK_SIZE) {
        let chunk: HashSet<Address> = chunk.iter().copied().collect();
        let classifications = resolver_client
            .resolve_address_classifications_in_chain(chain_type, chain_id, chunk)
            .await
            .with_context(|| {
                format!(
                    "Could not resolve address classifications on chain with type {chain_type} and id {chain_id}"
                )
            })?;

        for (address, classification) in classifications {
            if classification.is_contract && !classification.is_multisig {
                allowed.remove(&address);
            }
        }
    }

    Ok(allowed)
}
