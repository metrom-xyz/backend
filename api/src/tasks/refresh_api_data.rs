use std::{collections::HashMap, sync::Arc};

use alloy::primitives::B256;
use anyhow::Context;
use metrom_commons::{
    get_nested, nested_entry_or_default,
    types::{
        ByChainTypeAndId, address::Address, distributable::Distributable,
        specification::Distribution,
    },
};
use metrom_resolver_client::{CampaignAprDataSelector, ResolverClient};

use crate::db::{
    Db,
    api_data::{ApiDataBundle, MeasurableDistributables},
};

pub struct RefreshApiDataParams {
    pub db: Arc<Db>,
    pub resolver: Arc<ResolverClient>,
}

pub async fn refresh_api_data(params: Arc<RefreshApiDataParams>) -> anyhow::Result<()> {
    tracing::info!("Refreshing API datas");

    let campaigns = params
        .db
        .get_api_measurable_campaigns()
        .await
        .context("Could not fetch API measurable campaigns")?;

    let mut selector: ByChainTypeAndId<HashMap<B256, CampaignAprDataSelector>> = HashMap::new();
    for campaign in &campaigns {
        nested_entry_or_default!(selector, campaign.chain_type, campaign.chain_id).insert(
            campaign.id,
            CampaignAprDataSelector {
                from: campaign.from,
                to: campaign.to,
                distributables: match campaign.distributables {
                    MeasurableDistributables::Rewards(ref rewards) => rewards
                        .iter()
                        .map(|reward| Distributable {
                            asset: reward.asset,
                            amount: reward.amount,
                            remaining: reward.remaining,
                        })
                        .collect(),
                    MeasurableDistributables::FixedPoints(ref fixed_points) => {
                        vec![Distributable {
                            asset: Address::ZERO_B160,
                            amount: fixed_points.amount,
                            remaining: fixed_points.remaining,
                        }]
                    }
                },
                target: campaign.target.clone(),
                specification: campaign.specification.clone(),
            },
        );
    }

    let apr_data = params
        .resolver
        .resolve_apr_data(selector)
        .await
        .context("Could not resolve APR data")?;

    let mut bundles = vec![];
    'outer: for campaign in campaigns {
        let chain_type = campaign.chain_type;
        let chain_id = campaign.chain_id;
        let id = campaign.id;

        if let Some(chain_apr_data) = get_nested!(apr_data, chain_type, chain_id)
            && let Some(campaign_apr_data) = get_nested!(chain_apr_data.by_campaign, id)
        {
            let apr = if let Some(Distribution::Fixed(fixed)) = campaign
                .specification
                .and_then(|specification| specification.distribution)
            {
                Some(fixed.apr)
            } else {
                campaign_apr_data.apr
            };

            let mut distributable_usd_prices: HashMap<Address, f64> = HashMap::new();
            match campaign.distributables {
                MeasurableDistributables::Rewards(rewards) => {
                    for reward in rewards {
                        let asset = reward.asset;

                        if let Some(usd_price) =
                            get_nested!(chain_apr_data.distributable_usd_prices, asset)
                        {
                            distributable_usd_prices.insert(asset, *usd_price);
                        } else {
                            tracing::warn!(
                                "Could not find USD price for distributable {asset} in chain with type {chain_type} and id {chain_id} for campaign with id {id}"
                            );
                            continue 'outer;
                        }
                    }
                }
                MeasurableDistributables::FixedPoints(_) => {}
            };

            bundles.push(ApiDataBundle {
                chain_type,
                chain_id,
                id,
                apr,
                usd_tvl: campaign_apr_data.total_usd_tvl,
                daily_usd_rewards: campaign_apr_data.daily_usd_rewards,
                daily_points_per_1k: campaign_apr_data.daily_points_per_1k,
                distributable_usd_prices,
            });
        } else {
            tracing::warn!(
                "Could not find APR data in chain with type {chain_type} and id {chain_id} for campaign with id {id}"
            );
        }
    }

    let bundles_len = bundles.len();

    tracing::info!("Refreshing API datas for {bundles_len} campaigns");
    params.db.store_api_data(bundles).await?;
    tracing::info!("Refreshed API datas for {bundles_len} campaigns");

    Ok(())
}
