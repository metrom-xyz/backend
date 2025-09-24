mod process;

use std::{collections::HashMap, sync::Arc};

use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::{
    clients::defillama::DefiLlamaClient,
    types::{BlockNumberAndTimestamp, address::Address, chain_type::ChainType},
};
use metrom_data_sources::registry::DataSourcesRegistry;
use metrom_points_commons::LiquidityLandPosition;
use metrom_resolver_client::ResolverClient;
use process::{
    amm_pool_liquidity::process_amm_pool_liquidity_campaign,
    amm_pool_net_swap_volume::process_amm_pool_net_swap_volume_campaign,
    base::process_base_campaign,
};
use tokio::task::JoinSet;
use tracing::Instrument;

use crate::{
    db::Queryable,
    distributor::Booster,
    tasks::process::gmx_v1_liquidity::process_gmx_v1_liquidity_campaign,
    types::{
        campaign::{Campaign, CampaignTarget},
        config::LiquidityLandConfig,
    },
};

#[derive(Clone)]
pub struct UpdateCampaignsParams {
    pub db: Arc<dyn Queryable>,
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub defillama_ids: HashMap<String, Address>,
    pub defillama_client: Arc<DefiLlamaClient>,
    pub resolver: Arc<ResolverClient>,
    pub data_sources_registry: Arc<DataSourcesRegistry>,
    pub liquidity_land_configs: HashMap<String, LiquidityLandConfig>,
}

#[tracing::instrument(skip_all)]
pub async fn update_campaigns_in_chain_for_brand(
    params: Arc<UpdateCampaignsParams>,
) -> anyhow::Result<()> {
    let latest_valid_block = params
        .resolver
        .resolve_latest_safe_block(params.chain_type, params.chain_id)
        .in_current_span()
        .await
        .with_context(|| {
            format!(
                "Could not resolve latest safe block in chain with type {} and id {}",
                params.chain_type, params.chain_id
            )
        })?;

    let processable_campaigns = params
        .db
        .get_processable_campaigns(
            params.chain_type,
            params.chain_id,
            &latest_valid_block.timestamp,
        )
        .in_current_span()
        .await
        .with_context(|| {
            format!(
                "Could not get processable campaigns in chain with type {} and id {}",
                params.chain_type, params.chain_id
            )
        })?;

    let processable_campaigns_amount = processable_campaigns.len();
    if processable_campaigns_amount > 0 {
        tracing::info!("{processable_campaigns_amount} campaign(s) are in a processable state");
    } else {
        tracing::info!("No processable campaigns found, returning early");
        return Ok(());
    }

    let resolved_token_prices = fetch_token_prices(
        params.defillama_ids.clone(),
        params.defillama_client.clone(),
    )
    .in_current_span()
    .await?;

    let liquidity_land_boosters = fetch_liquidity_land_boosters(&params.liquidity_land_configs)
        .in_current_span()
        .await?;

    let mut join_set = JoinSet::new();
    for campaign in processable_campaigns.into_iter() {
        join_set.spawn(update_campaign(
            params.db.clone(),
            params.chain_type,
            params.chain_id,
            params.resolver.clone(),
            params.data_sources_registry.clone(),
            latest_valid_block.timestamp,
            campaign,
            resolved_token_prices.clone(),
            liquidity_land_boosters.clone(),
        ));
    }

    while let Some(join_result) = join_set.join_next().in_current_span().await {
        match join_result {
            Err(err) => {
                tracing::error!("An error occurred while joining a campaign update task: {err:?}");
            }
            Ok(task_result) => {
                if let Err(err) = task_result {
                    tracing::error!("An error occurred in a campaign update task: {err:?}");
                }
            }
        };
    }

    tracing::info!("{processable_campaigns_amount} campaign(s) have been processed",);

    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn update_campaign(
    db: Arc<dyn Queryable>,
    chain_type: ChainType,
    chain_id: i32,
    resolver: Arc<ResolverClient>,
    data_sources_registry: Arc<DataSourcesRegistry>,
    to: NaiveDateTime,
    mut campaign: Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    liquidity_land_boosters: Arc<HashMap<String, Booster>>,
) -> anyhow::Result<()> {
    let activation_block = if campaign.updated_at.is_none() {
        Some(
            activate_campaign(resolver.clone(), &mut campaign)
                .in_current_span()
                .await
                .with_context(|| format!("Could not activate campaign with id {}", campaign.id))?,
        )
    } else {
        None
    };

    let from = campaign.updated_at.unwrap();
    let to = to.min(campaign.to);

    if from == to {
        tracing::warn!(
            "Update period's from ({}) is the same as the to ({}) for campaign {}, skipping update cycle",
            from,
            to,
            campaign.id
        );
        return Ok(());
    }

    let processed_campaign = match campaign.target {
        CampaignTarget::LiquityV2Debt(ref target)
        | CampaignTarget::LiquityV2StabilityPool(ref target) => process_base_campaign(
            db.clone(),
            chain_type,
            chain_id,
            data_sources_registry.clone(),
            liquidity_land_boosters.clone(),
            &campaign,
            activation_block,
            from,
            to,
            target,
        )
        .in_current_span()
        .await
        .with_context(|| format!("Could not process base campaign with id {}", campaign.id))?,
        CampaignTarget::AmmPoolLiquidity(ref target) => process_amm_pool_liquidity_campaign(
            db.clone(),
            data_sources_registry.clone(),
            &campaign,
            resolved_token_prices,
            activation_block,
            from,
            to,
            target.amm,
            &target.dex,
            target.pool_id,
            target.invert_tokens,
            target.weight_target_token,
            target.price_range.clone(),
        )
        .in_current_span()
        .await
        .with_context(|| {
            format!(
                "Could not process AMM pool liquidity campaign with id {}",
                campaign.id
            )
        })?,
        CampaignTarget::AmmPoolNetSwapVolume(ref target) => {
            process_amm_pool_net_swap_volume_campaign(
                db.clone(),
                data_sources_registry.clone(),
                &campaign,
                resolved_token_prices,
                from,
                to,
                target.pool_id,
                target.token_address,
                target.token_decimals,
            )
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not process AMM pool net swap volume campaign with id {}",
                    campaign.id
                )
            })?
        }
        CampaignTarget::GmxV1Liquidity(ref target) => process_gmx_v1_liquidity_campaign(
            db.clone(),
            chain_type,
            chain_id,
            data_sources_registry.clone(),
            &campaign,
            activation_block,
            from,
            to,
            &target.brand,
        )
        .in_current_span()
        .await
        .with_context(|| {
            format!(
                "Could not process GMX v1 liquidity campaign with id {}",
                campaign.id
            )
        })?,
    };

    campaign.updated_at = Some(to);

    db.save_processed_campaign(campaign, processed_campaign)
        .in_current_span()
        .await
}

async fn fetch_token_prices(
    defillama_ids: HashMap<String, Address>,
    defillama_client: Arc<DefiLlamaClient>,
) -> anyhow::Result<Arc<HashMap<Address, f64>>> {
    let mut resolved_defillama_ids: HashMap<String, Vec<Address>> = HashMap::new();
    for (defillama_id, address) in defillama_ids.iter() {
        resolved_defillama_ids
            .entry(defillama_id.clone())
            .or_default()
            .push(*address);
    }

    let mut resolved_token_prices = HashMap::new();
    for (id, usd_price) in defillama_client
        .fetch_prices(resolved_defillama_ids.keys().cloned().collect())
        .in_current_span()
        .await
        .context("Could not fetch token USD prices from DefiLlama")?
        .into_iter()
    {
        for address in resolved_defillama_ids
            .remove(&id)
            .with_context(|| format!("Could not map DefiLlama id {id} back to address"))?
            .into_iter()
        {
            resolved_token_prices.insert(address, usd_price);
        }
    }

    Ok(Arc::new(resolved_token_prices))
}

async fn fetch_liquidity_land_boosters(
    liquidity_land_configs: &HashMap<String, LiquidityLandConfig>,
) -> anyhow::Result<Arc<HashMap<String, Booster>>> {
    let mut boosters: HashMap<String, Booster> = HashMap::new();

    for (brand, config) in liquidity_land_configs.iter() {
        let response: Vec<LiquidityLandPosition> = reqwest::get(config.endpoint.clone())
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not fetch Liquidity Land positions from endpoint {}",
                    config.endpoint.clone()
                )
            })?
            .json()
            .in_current_span()
            .await
            .with_context(|| {
                format!(
                    "Could not deserialize Liquidity Land positions from endpoint {}",
                    config.endpoint.clone()
                )
            })?;

        let booster = boosters.entry(brand.clone()).or_insert_with(|| Booster {
            positions: HashMap::new(),
            multiplier: config.multiplier,
        });

        for item in response {
            let address = match item.wallet_address.parse::<Address>() {
                Ok(address) => address,
                Err(_) => {
                    continue;
                }
            };
            booster.positions.insert(address, item.date.naive_utc());
        }
    }

    Ok(Arc::new(boosters))
}

async fn activate_campaign(
    resolver: Arc<ResolverClient>,
    campaign: &mut Campaign,
) -> anyhow::Result<BlockNumberAndTimestamp> {
    let activation_block = resolver
        .resolve_block_at(campaign.chain_type, campaign.chain_id, campaign.from)
        .in_current_span()
        .await?;
    campaign.updated_at = Some(campaign.from);
    Ok(activation_block)
}
