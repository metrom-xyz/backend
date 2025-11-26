use std::{i64, time::Duration};

use anyhow::Context;
use chrono::{DateTime, Utc};
use metrom_commons::{
    clients::{RetryableReqwestClient, get_retryable_http_client},
    types::chain_type::ChainType,
};
use moka::future::Cache;
use serde::Deserialize;

use crate::db::campaigns::{
    Campaign, CampaignStatus, ExtendedCampaignTarget, PaginatedCampaigns,
    TurtleIncentive as ProcessedTurtleIncentive,
};

const URL: &str = "https://api.turtle.xyz";
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleChain {
    chain_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleReceiptToken {
    chain: TurtleChain,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleIncentive {
    id: String,
    name: String,
    icon_url: String,
    r#yield: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleVaultConfig {
    performance_fee: Option<f64>,
    management_fee: Option<f64>,
    deposit_fee: Option<f64>,
    withdrawal_fee: Option<f64>,
}

#[derive(Debug, Deserialize)]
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
    organization: TurtleOrganization,
    opportunities: Vec<TurtleOpportunity>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleProductsResponse {
    products: Vec<TurtleProduct>,
}

pub struct TurtleApiClient {
    client: RetryableReqwestClient,
    supported_chains: Vec<i32>,
    supported_products: Vec<String>,
    cache: Cache<u8, PaginatedCampaigns>,
}

impl TurtleApiClient {
    pub fn new(
        supported_chains: Vec<i32>,
        supported_products: Vec<String>,
        cache_ttl: Duration,
    ) -> Result<Self, reqwest::Error> {
        Ok(Self {
            client: get_retryable_http_client(TIMEOUT)?,
            supported_chains,
            supported_products,
            cache: Cache::builder().time_to_live(cache_ttl).build(),
        })
    }

    pub async fn fetch_opportunities_as_campaigns(
        &self,
        chain_types: Option<Vec<ChainType>>,
        chain_ids: Option<Vec<i32>>,
        statuses: Option<Vec<CampaignStatus>>,
        tvl_range: Option<(f64, f64)>,
    ) -> anyhow::Result<PaginatedCampaigns> {
        if let Some(campaigns) = self.cache.get(&1).await {
            return Ok(campaigns);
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

        let mut campaigns = vec![];
        for product in response.products {
            let product_name = product.name;
            if !self.supported_products.contains(&product_name) {
                continue;
            }

            let product_id = product.id;
            let product_icon_url = product.organization.icon_url;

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
                    })? && self.filter_campaign(&campaign, chain_types.as_ref(), chain_ids.as_ref(), statuses.as_ref(), tvl_range)
                {
                    campaigns.push(campaign);
                }
            }
        }

        let campaigns = PaginatedCampaigns {
            total_items: campaigns.len() as i64,
            campaigns,
        };

        self.cache.insert(1, campaigns.clone()).await;

        Ok(campaigns)
    }

    pub async fn fetch_opportunity_as_campaign_by_id(
        &self,
        id: String,
    ) -> anyhow::Result<Option<Campaign>> {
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
            .with_context(|| format!("Could not fetch Turtle products"))?
            .json()
            .await
            .with_context(|| format!("Could not deserialize Turtle products"))?;

        for product in response.products {
            if product.id != filtered_product_id {
                continue;
            }
            if !self.supported_products.contains(&product.name) {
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

        let mut apr = None;
        let mut incentives = Vec::with_capacity(opportunity.incentives.len());
        for raw_incentive in opportunity.incentives {
            if let Some(opp_apr) = raw_incentive.r#yield {
                apr = Some(apr.unwrap_or(0.0) + opp_apr);
            }
            incentives.push(ProcessedTurtleIncentive {
                id: raw_incentive.id,
                name: raw_incentive.name,
                icon_url: raw_incentive.icon_url,
                apr: raw_incentive.r#yield,
            });
        }

        Ok(Some(Campaign {
            chain_type: ChainType::Evm,
            chain_id,
            id: format!("turtle-{}-{}", product_name, opportunity.id),
            from: opportunity.created_at.naive_utc(),
            to: if opportunity.deposit_disabled {
                opportunity.created_at.naive_utc()
            } else {
                DateTime::from_timestamp(i32::MAX as i64, 0)
                    .unwrap()
                    .naive_utc()
            },
            created_at: opportunity.created_at.naive_utc(),
            updated_at: Some(opportunity.updated_at.naive_utc()),
            snapshotted_at: None,
            target: ExtendedCampaignTarget::Turtle {
                product_id: product_id,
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
            apr: apr,
            usd_tvl: if opportunity.deposit_disabled {
                None
            } else {
                Some(opportunity.tvl)
            },
            specification: None,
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

        if let Some(ref statuses) = statuses {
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

        return true;
    }
}

// uncomment this for a quick test
// #[cfg(test)]
// mod test {
//     use super::*;

//     use std::{collections::HashMap, time::Duration};

//     use metrom_commons::types::chain_type::ChainType;

//     use crate::types::config::ChainTypeAndId;

//     #[tokio::test]
//     pub async fn test_fetch_turtle_campaigns() {
//         let mut supported_products = HashMap::new();
//         supported_products.insert(
//             "katana".to_string(),
//             ChainTypeAndId {
//                 chain_type: ChainType::Evm,
//                 chain_id: 747474,
//             },
//         );
//         supported_products.insert(
//             "linea".to_string(),
//             ChainTypeAndId {
//                 chain_type: ChainType::Evm,
//                 chain_id: 59144,
//             },
//         );

//         let client = TurtleApiClient::new(supported_products, Duration::from_secs(5)).unwrap();
//         let campaigns = client
//             .fetch_opportunities_as_campaigns(None, None, None, None)
//             .await
//             .unwrap();
//         println!("{}", campaigns.total_items);
//     }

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
// }
