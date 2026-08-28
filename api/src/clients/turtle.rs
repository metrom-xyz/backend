use std::{collections::HashMap, time::Duration};

use anyhow::Context;
use chrono::{DateTime, Utc};
use metrom_commons::{
    clients::{RetryableReqwestClient, get_retryable_http_client},
    types::chain_type::ChainType,
};
use moka::future::Cache;
use serde::Deserialize;

use crate::{
    db::campaigns::{
        Campaign, CampaignStatus, ExtendedCampaignTarget, PaginatedData,
        TurtleIncentive as ProcessedTurtleIncentive,
    },
    routes::v2::projects::Project,
};

const URL: &str = "https://earn.turtle.xyz";
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleChain {
    slug: String,
    chain_id: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleToken {
    logo_url: Option<String>,
    chain: TurtleChain,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleCurator {
    name: String,
    icon_url: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleIncentive {
    id: String,
    name: String,
    icon_url: String,
    apr: Option<f64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleOpportunity {
    id: String,
    name: String,
    description: String,
    tvl: f64,
    estimated_apr: Option<f64>,
    receipt_token: Option<TurtleToken>,
    deposit_tokens: Vec<TurtleToken>,
    #[serde(default)]
    curator: Option<TurtleCurator>,
    incentives: Vec<TurtleIncentive>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleOpportunitiesResponse {
    opportunities: Vec<TurtleOpportunity>,
}

#[derive(Clone)]
struct OpportunityBundle {
    pub chain_id: i32,
    pub product_id: String,
    pub product_slug: String,
    pub product_icon_url: String,
    pub opportunity: TurtleOpportunity,
}

pub struct TurtleApiClient {
    client: RetryableReqwestClient,
    supported_chains: Vec<i32>,
    supported_products: Vec<String>,
    all_opportunities_cache: Cache<u8, Vec<OpportunityBundle>>,
    all_campaigns_cache: Cache<u8, Vec<Campaign>>,
    single_campaigns_cache: Cache<String, Campaign>,
}

impl TurtleApiClient {
    pub fn new(
        supported_chains: Vec<i32>,
        supported_products: Vec<String>,
        cache_ttl: Duration,
    ) -> Result<Self, reqwest_middleware::reqwest::Error> {
        Ok(Self {
            client: get_retryable_http_client(TIMEOUT)?,
            supported_chains,
            supported_products,
            all_opportunities_cache: Cache::builder().time_to_live(cache_ttl).build(),
            all_campaigns_cache: Cache::builder().time_to_live(cache_ttl).build(),
            single_campaigns_cache: Cache::builder().time_to_live(cache_ttl).build(),
        })
    }

    async fn fetch_all_supported_opportunities(&self) -> anyhow::Result<Vec<OpportunityBundle>> {
        if let Some(opportunities) = self.all_opportunities_cache.get(&1).await {
            return Ok(opportunities);
        }

        let response: TurtleOpportunitiesResponse = self
            .client
            .get(format!("{URL}/v1/opportunities/"))
            .send()
            .await
            .context("Could not fetch Turtle opportunities")?
            .json()
            .await
            .context("Could not deserialize Turtle opportunities")?;

        let mut opportunities = vec![];
        for opportunity in response.opportunities {
            if !self.supported_products.contains(&opportunity.name) {
                continue;
            }

            let chain = match opportunity
                .receipt_token
                .as_ref()
                .or_else(|| opportunity.deposit_tokens.first())
            {
                Some(token) => &token.chain,
                None => {
                    tracing::warn!(
                        "Turtle opportunity {} ({}) has no receipt nor deposit token to derive the chain from, skipping it",
                        opportunity.id,
                        opportunity.name
                    );
                    continue;
                }
            };
            let chain_slug = chain.slug.clone();

            let chain_id: i32 = match chain.chain_id.parse() {
                Ok(chain_id) => chain_id,
                Err(err) => {
                    tracing::warn!(
                        "Could not deserialize chain id {} to i32, skipping opportunity {} ({}): {:?}",
                        chain.chain_id,
                        opportunity.id,
                        opportunity.name,
                        err
                    );
                    continue;
                }
            };
            if !self.supported_chains.contains(&chain_id) {
                continue;
            }

            let product_id = opportunity
                .curator
                .as_ref()
                .map(|curator| curator.name.clone())
                .unwrap_or_default();
            let product_icon_url = opportunity
                .deposit_tokens
                .first()
                .and_then(|token| token.logo_url.clone())
                .or_else(|| {
                    opportunity
                        .curator
                        .as_ref()
                        .map(|curator| curator.icon_url.clone())
                })
                .unwrap_or_default();

            opportunities.push(OpportunityBundle {
                chain_id,
                product_id,
                product_slug: chain_slug,
                product_icon_url,
                opportunity,
            });
        }

        self.all_opportunities_cache
            .insert(1, opportunities.clone())
            .await;

        Ok(opportunities)
    }

    pub async fn fetch_opportunities_as_campaigns(
        &self,
        chain_types: Option<Vec<ChainType>>,
        chain_ids: Option<Vec<i32>>,
        statuses: Option<Vec<CampaignStatus>>,
        tvl_range: Option<(f64, f64)>,
    ) -> anyhow::Result<PaginatedData<Campaign>> {
        if let Some(campaigns) = self.all_campaigns_cache.get(&1).await {
            let mut filtered_campaigns = vec![];

            for campaign in campaigns {
                if self.filter_campaign(
                    &campaign,
                    chain_types.as_ref(),
                    chain_ids.as_ref(),
                    statuses.as_ref(),
                    tvl_range,
                ) {
                    filtered_campaigns.push(campaign);
                }
            }

            return Ok(PaginatedData {
                total_items: filtered_campaigns.len() as i64,
                campaigns: filtered_campaigns,
            });
        }

        let opportunities = self
            .fetch_all_supported_opportunities()
            .await
            .context("Could not fetch all supported Turtle opportunities")?;

        let mut unfiltered_campaigns = vec![];
        let mut filtered_campaigns = vec![];
        for bundle in opportunities {
            let opportunity_id = bundle.opportunity.id.clone();
            let product_id = bundle.product_id.clone();

            if let Some(campaign) = self
                .opportunity_to_campaign(
                    bundle.chain_id,
                    bundle.product_id.clone(),
                    bundle.product_icon_url.clone(),
                    bundle.opportunity,
                )
                .with_context(|| {
                    format!(
                        "Could not process opportunity with id {opportunity_id} on product with id {product_id}"
                    )
                })?
            {
                self.single_campaigns_cache.insert(campaign.id.clone(), campaign.clone()).await;
                unfiltered_campaigns.push(campaign.clone());
                if self.filter_campaign(&campaign, chain_types.as_ref(), chain_ids.as_ref(), statuses.as_ref(), tvl_range) {
                    filtered_campaigns.push(campaign);
                }
            }
        }

        let campaigns = PaginatedData {
            total_items: filtered_campaigns.len() as i64,
            campaigns: filtered_campaigns,
        };

        self.all_campaigns_cache
            .insert(1, unfiltered_campaigns)
            .await;

        Ok(campaigns)
    }

    pub async fn fetch_opportunity_as_campaign_by_id(
        &self,
        id: String,
    ) -> anyhow::Result<Option<Campaign>> {
        if let Some(campaign) = self.single_campaigns_cache.get(&id).await {
            return Ok(Some(campaign));
        }

        self.fetch_opportunities_as_campaigns(None, None, None, None)
            .await
            .context("Could not fetch Turtle opportunities")?;

        Ok(self.single_campaigns_cache.get(&id).await)
    }

    pub async fn fetch_projects(&self) -> anyhow::Result<Vec<Project>> {
        let mut out: HashMap<String, Project> = HashMap::new();

        let opportunities = self
            .fetch_all_supported_opportunities()
            .await
            .context("Could not fetch all supported Turtle opportunities")?;

        let now = Utc::now().naive_local();
        for bundle in opportunities {
            let slug = format!("turtle-{}", bundle.product_slug);
            let Some(campaign) = self.opportunity_to_campaign(
                bundle.chain_id,
                bundle.product_id,
                bundle.product_icon_url,
                bundle.opportunity,
            )?
            else {
                continue;
            };

            let entry = out.entry(slug.clone()).or_insert(Project {
                slug,
                ..Default::default()
            });

            let entry = entry.campaigns.entry(ChainType::Evm).or_default();
            entry.total += 1;
            if campaign.from <= now && campaign.to >= now {
                entry.active += 1;
            }
        }

        Ok(out.into_values().collect())
    }

    fn opportunity_to_campaign(
        &self,
        chain_id: i32,
        product_id: String,
        product_icon_url: String,
        opportunity: TurtleOpportunity,
    ) -> anyhow::Result<Option<Campaign>> {
        if opportunity.incentives.is_empty() {
            return Ok(None);
        }

        let from = DateTime::from_timestamp(0, 0).unwrap().naive_utc();
        let to = DateTime::from_timestamp(i32::MAX as i64, 0)
            .unwrap()
            .naive_utc();

        let incentives = opportunity
            .incentives
            .into_iter()
            .map(|raw_incentive| ProcessedTurtleIncentive {
                id: raw_incentive.id,
                name: raw_incentive.name,
                icon_url: raw_incentive.icon_url,
                apr: raw_incentive.apr,
            })
            .collect();

        Ok(Some(Campaign {
            chain_type: ChainType::Evm,
            chain_id,
            id: format!("turtle-{}", opportunity.id),
            from,
            to,
            created_at: from,
            updated_at: None,
            snapshotted_at: None,
            target: ExtendedCampaignTarget::Turtle {
                product_id,
                opportunity_id: opportunity.id,
                name: opportunity.name,
                description: opportunity.description,
                icon_url: product_icon_url,
                incentives,
                performance_fee: None,
                management_fee: None,
                deposit_fee: None,
                withdrawal_fee: None,
            },
            distributables: None,
            apr: opportunity.estimated_apr,
            usd_tvl: Some(opportunity.tvl),
            specification: None,
            accounts_incentivized: None,
            opportunities_amount: None,
            has_kpi: None,
        }))
    }

    fn filter_campaign(
        &self,
        campaign: &Campaign,
        chain_types: Option<&Vec<ChainType>>,
        chain_ids: Option<&Vec<i32>>,
        statuses: Option<&Vec<CampaignStatus>>,
        tvl_range: Option<(f64, f64)>,
    ) -> bool {
        if chain_types
            .as_ref()
            .is_some_and(|chain_types| !chain_types.contains(&campaign.chain_type))
        {
            return false;
        }

        if chain_ids
            .as_ref()
            .is_some_and(|chain_ids| !chain_ids.contains(&campaign.chain_id))
        {
            return false;
        }

        if let Some(statuses) = statuses {
            let now = Utc::now().naive_utc();

            let matches_status = statuses.iter().any(|status| match status {
                CampaignStatus::Upcoming => now < campaign.from,
                CampaignStatus::Active => now >= campaign.from && now <= campaign.to,
                CampaignStatus::Expired => now > campaign.to,
            });

            if !matches_status {
                return false;
            }
        }

        if let Some((from_tvl, to_tvl)) = tvl_range
            && campaign
                .usd_tvl
                .is_none_or(|usd_tvl| usd_tvl < from_tvl || usd_tvl > to_tvl)
        {
            return false;
        }

        true
    }
}

// uncomment this for a quick test
// #[cfg(test)]
// mod test {
//     use super::*;

//     use std::time::Duration;

// #[tokio::test]
// pub async fn test_fetch_turtle_campaigns() {
//     let supported_chains = vec![747474];
//     let supported_products = vec!["katana".to_string(), "linea".to_string()];
//     let client =
//         TurtleApiClient::new(supported_chains, supported_products, Duration::from_secs(5))
//             .unwrap();
//     let campaigns = client
//         .fetch_opportunities_as_campaigns(None, None, None, None)
//         .await
//         .unwrap();
//     println!("{}", campaigns.total_items);
// }

// #[tokio::test]
// pub async fn test_fetch_turtle_club_campaign_by_id() {
//     let mut supported_chains = HashMap::new();
//     supported_chains.insert(
//         "katana".to_string(),
//         ChainTypeAndId {
//             chain_type: ChainType::Evm,
//             chain_id: 747474,
//         },
//     );
//     supported_chains.insert(
//         "linea".to_string(),
//         ChainTypeAndId {
//             chain_type: ChainType::Evm,
//             chain_id: 59144,
//         },
//     );

//     let client = TurtleClubApiClient::new(supported_chains, Duration::from_secs(5)).unwrap();
//     let campaign = client
//         .fetch_vault_as_campaign_by_id(
//             "turtle-club-katana-883d5621-bd7d-4e7f-adda-6e69307e7dbf".into(),
//         )
//         .await
//         .unwrap();
//     println!("{campaign:?}");
// }

//     #[tokio::test]
//     pub async fn test_fetch_turtle_projects() {
//         let supported_chains = vec![747474];
//         let supported_products = vec!["katana".to_string(), "linea".to_string()];
//         let client =
//             TurtleApiClient::new(supported_chains, supported_products, Duration::from_secs(5))
//                 .unwrap();
//         let projects = client.fetch_projects().await.unwrap();
//         println!("{:?}", projects);
//     }

//     #[tokio::test]
//     async fn test_name_allowlist() {
//         let names = vec![
//             "Katana AUSD".to_string(),
//             "Katana USDC".to_string(),
//             "Katana USDT".to_string(),
//             "Katana WBTC".to_string(),
//             "Katana WETH".to_string(),
//         ];
//         let client =
//             TurtleApiClient::new(vec![747474, 59144], names, Duration::from_secs(10)).unwrap();

//         let campaigns = client
//             .fetch_opportunities_as_campaigns(None, None, None, None)
//             .await
//             .unwrap();
//         println!("total campaigns: {}", campaigns.total_items);
//         for c in &campaigns.campaigns {
//             let name = match &c.target {
//                 ExtendedCampaignTarget::Turtle { name, .. } => name.clone(),
//                 _ => "?".into(),
//             };
//             println!("  {name} | {} chain={} apr={:?}", c.id, c.chain_id, c.apr);
//         }
//     }
// }
