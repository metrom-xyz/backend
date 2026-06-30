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

const URL: &str = "https://api.turtle.xyz";
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleChain {
    chain_id: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleReceiptToken {
    chain: TurtleChain,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleIncentive {
    id: String,
    name: String,
    icon_url: String,
    r#yield: Option<f64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleVaultConfig {
    performance_fee: Option<f64>,
    management_fee: Option<f64>,
    deposit_fee: Option<f64>,
    withdrawal_fee: Option<f64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleOpportunity {
    id: String,
    receipt_token: TurtleReceiptToken,
    deposit_disabled: bool,
    name: String,
    description: String,
    tvl: f64,
    incentives: Vec<TurtleIncentive>,
    vault_config: Option<TurtleVaultConfig>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleOrganization {
    icon_url: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleProduct {
    id: String,
    name: String,
    slug: String,
    organization: TurtleOrganization,
    opportunities: Vec<TurtleOpportunity>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleProductsResponse {
    products: Vec<TurtleProduct>,
}

#[derive(Clone)]
struct OpportunityBundle {
    pub chain_id: i32,
    pub product_id: String,
    pub product_slug: String,
    pub product_name: String,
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

        let response: TurtleProductsResponse = self
            .client
            .get(format!("{URL}/turtle/products"))
            .send()
            .await
            .context("Could not fetch Turtle products")?
            .json()
            .await
            .context("Could not deserialize Turtle products")?;

        let mut opportunities = vec![];
        for product in response.products {
            if !self.supported_products.contains(&product.slug) {
                continue;
            }

            for opportunity in product.opportunities {
                let chain_id: i32 = match opportunity.receipt_token.chain.chain_id.parse() {
                    Ok(chain_id) => chain_id,
                    Err(err) => {
                        tracing::warn!(
                            "Could not deserialize chain id {} to i32, skipping opportunity: {:?}",
                            opportunity.receipt_token.chain.chain_id,
                            err
                        );
                        continue;
                    }
                };
                if !self.supported_chains.contains(&chain_id) {
                    continue;
                }

                opportunities.push(OpportunityBundle {
                    chain_id,
                    product_id: product.id.clone(),
                    product_slug: product.slug.clone(),
                    product_name: product.name.clone(),
                    product_icon_url: product.organization.icon_url.clone(),
                    opportunity,
                });
            }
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
                    bundle.product_name.clone(),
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

        let id = id
            .strip_prefix("turtle-")
            .context("Could not strip prefix from id")?;

        let (filtered_product_id, filtered_opportunity_id) = id
            .split_once('-')
            .with_context(|| format!("Invalid Turtle campaign id {id} passed"))?;

        let response: TurtleProductsResponse = self
            .client
            .get(format!("{URL}/turtle/products"))
            .send()
            .await
            .context("Could not fetch Turtle products")?
            .json()
            .await
            .context("Could not deserialize Turtle products")?;

        for product in response.products {
            if product.id != filtered_product_id {
                continue;
            }
            if !self.supported_products.contains(&product.slug) {
                return Ok(None);
            }

            let product_id = product.id;
            let product_name = product.name;
            let product_icon_url = product.organization.icon_url;

            for opportunity in product.opportunities {
                if opportunity.id != filtered_opportunity_id {
                    continue;
                }

                let chain_id: i32 = match opportunity.receipt_token.chain.chain_id.parse() {
                    Ok(chain_id) => chain_id,
                    Err(err) => {
                        tracing::warn!(
                            "Could not deserialize chain id {} to i32, skipping opportunity: {:?}",
                            opportunity.receipt_token.chain.chain_id,
                            err
                        );
                        continue;
                    }
                };
                if !self.supported_chains.contains(&chain_id) {
                    continue;
                }

                let opportunity_id = opportunity.id.clone();

                if let Some(campaign) = self
                    .opportunity_to_campaign(
                        chain_id,
                        product_id.clone(),
                        product_name.clone(),
                        product_icon_url.clone(),
                        opportunity,
                    )
                    .with_context(|| {
                        format!(
                            "Could not process opportunity with id {opportunity_id} on product with id {product_id}"
                        )
                    })?
                {
                    return Ok(Some(campaign));
                }
            }
        }

        Ok(None)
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
                bundle.product_name,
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
        product_name: String,
        product_icon_url: String,
        opportunity: TurtleOpportunity,
    ) -> anyhow::Result<Option<Campaign>> {
        if opportunity.vault_config.is_none() {
            return Ok(None);
        }

        let vault_config = opportunity.vault_config.unwrap();

        if opportunity.incentives.is_empty() {
            return Ok(None);
        }

        let to = if opportunity.deposit_disabled {
            opportunity.created_at.naive_utc()
        } else {
            DateTime::from_timestamp(i32::MAX as i64, 0)
                .unwrap()
                .naive_utc()
        };

        let now = Utc::now().naive_local();
        let mut apr = None;
        let mut incentives = Vec::with_capacity(opportunity.incentives.len());
        for raw_incentive in opportunity.incentives {
            if to >= now
                && let Some(opp_apr) = raw_incentive.r#yield
            {
                apr = Some(apr.unwrap_or(0.0) + opp_apr);
            }
            incentives.push(ProcessedTurtleIncentive {
                id: raw_incentive.id,
                name: raw_incentive.name,
                icon_url: raw_incentive.icon_url,
                apr: if to >= now {
                    raw_incentive.r#yield
                } else {
                    None
                },
            });
        }

        Ok(Some(Campaign {
            chain_type: ChainType::Evm,
            chain_id,
            id: format!("turtle-{}-{}", product_name, opportunity.id),
            from: opportunity.created_at.naive_utc(),
            to,
            created_at: opportunity.created_at.naive_utc(),
            updated_at: Some(opportunity.updated_at.naive_utc()),
            snapshotted_at: None,
            target: ExtendedCampaignTarget::Turtle {
                product_id,
                opportunity_id: opportunity.id,
                name: opportunity.name,
                description: opportunity.description,
                icon_url: product_icon_url,
                incentives,
                performance_fee: vault_config.performance_fee,
                management_fee: vault_config.management_fee,
                deposit_fee: vault_config.deposit_fee,
                withdrawal_fee: vault_config.withdrawal_fee,
            },
            distributables: None,
            apr,
            usd_tvl: if opportunity.deposit_disabled {
                None
            } else {
                Some(opportunity.tvl)
            },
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
// }
