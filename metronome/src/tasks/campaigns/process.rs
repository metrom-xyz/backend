mod aave_v3;
mod amm_pool_liquidity;
mod distributor;
mod empty;
mod gmx_v1_liquidity;
mod hold_fungible_asset;
mod liquity_v2;
mod odyssey;
mod partner_actions;

use std::sync::Arc;

use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        address::Address, campaign_target::CampaignTarget, chain_type::ChainType,
        specification::Specification,
    },
};
use metrom_data_sources::{registry::DataSourcesRegistry, traits::DataSource};
use metrom_resolver_client::ResolverClient;
use tokio::task::JoinSet;
use tracing::Instrument;

use crate::{
    tasks::campaigns::process::{
        aave_v3::base::AaveV3Action,
        liquity_v2::{debt::DebtLiquityV2Marker, stability_pool::StabilityPoolLiquityV2Marker},
    },
    types::campaigns::{
        CampaignProcessor, DistributionPeriod, ProcessCampaignContext, ProcessableBundle,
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
) -> anyhow::Result<()> {
    let processable_bundles = db
        .get_processable_bundles(chain_type, chain_id, &to_timestamp)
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

    let mut join_set = JoinSet::new();
    for bundle in processable_bundles.into_iter() {
        join_set.spawn(
            process_bundle(
                chain_type,
                chain_id,
                db.clone(),
                to_timestamp,
                bundle,
                resolver.clone(),
                data_sources.clone(),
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

pub async fn process_bundle(
    chain_type: ChainType,
    chain_id: i32,
    db: Arc<Db>,
    to_timestamp: NaiveDateTime,
    bundle: ProcessableBundle,
    resolver_client: Arc<ResolverClient>,
    data_sources_registry: Arc<DataSourcesRegistry>,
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
        additional_whitelist: None,
        additional_blacklist: None,
    };

    let processed_bundle = match target {
        CampaignTarget::AmmPoolLiquidity(target) => target.process((), context),
        CampaignTarget::LiquityV2Debt(target) => target.process(DebtLiquityV2Marker, context),
        CampaignTarget::LiquityV2StabilityPool(target) => {
            target.process(StabilityPoolLiquityV2Marker, context)
        }
        CampaignTarget::GmxV1Liquidity(target) => target.process((), context),
        CampaignTarget::Empty(target) => target.process((), context),
        CampaignTarget::AaveV3Supply(target) => target.process(AaveV3Action::Supply, context),
        CampaignTarget::AaveV3Borrow(target) => target.process(AaveV3Action::Borrow, context),
        CampaignTarget::AaveV3NetSupply(target) => target.process((), context),
        CampaignTarget::AaveV3BridgeAndSupply(target) => target.process((), context),
        CampaignTarget::JumperWhitelistedAmmPoolLiquidity(target) => target.process((), context),
        CampaignTarget::HoldFungibleAsset(target) => target.process((), context),
        CampaignTarget::Odyssey(target) => target.process((), context),
    }
    .await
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
