mod process;

use std::{collections::HashMap, sync::Arc};

use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::{
    clients::coingecko::CoingeckoClient,
    types::{BlockNumberAndTimestamp, address::Address, chain_type::ChainType},
};
use metrom_data_sources::{
    registry::DataSourcesRegistry,
    traits::amm::full_range_liquidity::FullRangeLiquidityProcessableAmmDataSource,
};
use metrom_points_commons::LiquidityLandPosition;
use metrom_resolver_client::ResolverClient;
use process::{
    amm_pool_liquidity::process_amm_pool_liquidity_campaign,
    amm_pool_net_swap_volume::process_amm_pool_net_swap_volume_campaign,
    liquity_v2::process_liquity_v2_campaign,
};
use tokio::task::JoinSet;
use tracing::{Instrument, error_span};

use crate::{
    data_sources::chateau::ChateauSubgraphClient,
    db::Queryable,
    distributor::Booster,
    tasks::process::{
        chateau::process_chateau_net_mint_campaign,
        gmx_v1_liquidity::process_gmx_v1_liquidity_campaign, odyssey::process_odyssey_campaign,
    },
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
    pub coingecko_ids: HashMap<String, Address>,
    pub coingecko_client: Arc<CoingeckoClient>,
    pub resolver: Arc<ResolverClient>,
    pub data_sources_registry: Arc<DataSourcesRegistry>,
    pub curves_registry: Arc<HashMap<String, Box<dyn FullRangeLiquidityProcessableAmmDataSource>>>,
    pub chateaus_registry: Arc<HashMap<String, ChateauSubgraphClient>>,
    pub liquidity_land_configs: HashMap<String, LiquidityLandConfig>,
}

#[tracing::instrument(skip_all)]
pub async fn update_campaigns_in_chain_for_brand(
    params: Arc<UpdateCampaignsParams>,
) -> anyhow::Result<()> {
    let latest_valid_block = params
        .resolver
        .resolve_latest_safe_block(params.chain_type, params.chain_id)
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
        params.coingecko_ids.clone(),
        params.coingecko_client.clone(),
    )
    .await?;

    let liquidity_land_boosters =
        fetch_liquidity_land_boosters(&params.liquidity_land_configs).await?;

    let mut join_set = JoinSet::new();
    for campaign in processable_campaigns.into_iter() {
        let campaign_id = campaign.id;
        join_set.spawn(
            update_campaign(
                params.db.clone(),
                params.chain_type,
                params.chain_id,
                params.resolver.clone(),
                params.data_sources_registry.clone(),
                params.curves_registry.clone(),
                params.chateaus_registry.clone(),
                latest_valid_block.timestamp,
                campaign,
                resolved_token_prices.clone(),
                liquidity_land_boosters.clone(),
            )
            .instrument(error_span!(
                "update_campaign",
                chain = params.chain_id,
                campaign_id = campaign_id
            )),
        );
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
    curves_registry: Arc<HashMap<String, Box<dyn FullRangeLiquidityProcessableAmmDataSource>>>,
    chateaus_registry: Arc<HashMap<String, ChateauSubgraphClient>>,
    to: NaiveDateTime,
    mut campaign: Campaign,
    resolved_token_prices: Arc<HashMap<Address, f64>>,
    liquidity_land_boosters: Arc<HashMap<String, Booster>>,
) -> anyhow::Result<()> {
    let activation_block = if campaign.updated_at.is_none() {
        Some(
            activate_campaign(resolver.clone(), &mut campaign)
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

    let campaign_id = campaign.id;

    let processed_campaign = match campaign.target.clone() {
        CampaignTarget::LiquityV2Debt(ref target)
        | CampaignTarget::LiquityV2StabilityPool(ref target) => process_liquity_v2_campaign(
            db.clone(),
            chain_type,
            chain_id,
            resolver.clone(),
            data_sources_registry.clone(),
            liquidity_land_boosters.clone(),
            campaign,
            activation_block,
            from,
            to,
            target,
        )
        .await
        .with_context(|| format!("Could not process base campaign with id {campaign_id}"))?,
        CampaignTarget::AmmPoolLiquidity(ref target) => process_amm_pool_liquidity_campaign(
            db.clone(),
            data_sources_registry.clone(),
            resolver.clone(),
            curves_registry.clone(),
            campaign,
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
        .await
        .with_context(|| {
            format!("Could not process AMM pool liquidity campaign with id {campaign_id}")
        })?,
        CampaignTarget::AmmPoolNetSwapVolume(ref target) => {
            process_amm_pool_net_swap_volume_campaign(
                db.clone(),
                data_sources_registry.clone(),
                resolver.clone(),
                campaign,
                resolved_token_prices,
                from,
                to,
                target.pool_id,
                target.token_address,
                target.token_decimals,
            )
            .await
            .with_context(|| {
                format!("Could not process AMM pool net swap volume campaign with id {campaign_id}")
            })?
        }
        CampaignTarget::GmxV1Liquidity(ref target) => process_gmx_v1_liquidity_campaign(
            db.clone(),
            chain_type,
            chain_id,
            resolver.clone(),
            data_sources_registry.clone(),
            campaign,
            activation_block,
            from,
            to,
            &target.brand,
        )
        .await
        .with_context(|| {
            format!("Could not process GMX v1 liquidity campaign with id {campaign_id}")
        })?,
        CampaignTarget::Odyssey(ref target) => process_odyssey_campaign(
            db.clone(),
            resolver.clone(),
            data_sources_registry.clone(),
            campaign,
            resolved_token_prices,
            activation_block,
            to,
            target,
        )
        .await
        .with_context(|| format!("Could not process Odyssey campaign with id {campaign_id}"))?,
        CampaignTarget::ChateauNetMint(ref target) => process_chateau_net_mint_campaign(
            db.clone(),
            chateaus_registry.clone(),
            campaign,
            from,
            to,
            target.brand.clone(),
        )
        .await
        .with_context(|| format!("Could not process Chateau campaign with id {campaign_id}"))?,
    };

    db.save_processed_campaign(processed_campaign).await
}

async fn fetch_token_prices(
    coingecko_ids: HashMap<String, Address>,
    coingecko_client: Arc<CoingeckoClient>,
) -> anyhow::Result<Arc<HashMap<Address, f64>>> {
    let mut resolved_coingecko_ids: HashMap<String, Vec<Address>> = HashMap::new();
    for (coingecko_id, address) in coingecko_ids.iter() {
        resolved_coingecko_ids
            .entry(coingecko_id.clone())
            .or_default()
            .push(*address);
    }

    let mut resolved_token_prices = HashMap::new();
    for (id, usd_price) in coingecko_client
        .fetch_prices(resolved_coingecko_ids.keys().cloned().collect())
        .await
        .context("Could not fetch token USD prices from Coingecko")?
        .into_iter()
    {
        for address in resolved_coingecko_ids
            .remove(&id)
            .with_context(|| format!("Could not map Coingecko id {id} back to address"))?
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
            .await
            .with_context(|| {
                format!(
                    "Could not fetch Liquidity Land positions from endpoint {}",
                    config.endpoint.clone()
                )
            })?
            .json()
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
        .await?;
    campaign.updated_at = Some(campaign.from);
    Ok(activation_block)
}
