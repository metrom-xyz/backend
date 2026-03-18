use std::{collections::HashMap, time::Duration};

use anyhow::Context;
use chrono::{DateTime, Utc};
use metrom_commons::{
    clients::{RetryableReqwestClient, get_retryable_http_client},
    types::{chain_type::ChainType, serde::SerdeF64},
};
use moka::future::Cache;
use serde::Deserialize;

use crate::{
    db::campaigns::{Campaign, CampaignStatus, ExtendedCampaignTarget, PaginatedData},
    routes::v2::projects::Project,
};

const URL: &str = "https://api.yieldseeker.xyz/v1/merkl/merklca1/data";
const TIMEOUT: Duration = Duration::from_secs(5);
const CACHE_KEY: usize = 1;
const BASE_CHAIN_ID: i32 = 8453;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    tvl: SerdeF64,
    apr: SerdeF64,
}

pub struct YieldSeekerApiClient {
    client: RetryableReqwestClient,
    cache: Cache<usize, Campaign>,
}

impl YieldSeekerApiClient {
    pub fn new(cache_ttl: Duration) -> Result<Self, reqwest_middleware::reqwest::Error> {
        Ok(Self {
            client: get_retryable_http_client(TIMEOUT)?,
            cache: Cache::builder().time_to_live(cache_ttl).build(),
        })
    }

    async fn fetch_campaign_uncached(&self) -> anyhow::Result<Campaign> {
        let response: Response = self
            .client
            .get(URL)
            .send()
            .await
            .context("Could not fetch YieldSeeker campaign")?
            .json()
            .await
            .context("Could not deserialize YieldSeeker campaign")?;

        Ok(Campaign {
            chain_type: ChainType::Evm,
            chain_id: BASE_CHAIN_ID,
            id: "yield-seeker".to_string(),
            from: DateTime::UNIX_EPOCH.naive_utc(),
            to: DateTime::from_timestamp(i32::MAX as i64, 0)
                .unwrap()
                .naive_utc(),
            created_at: DateTime::UNIX_EPOCH.naive_utc(),
            updated_at: None,
            snapshotted_at: None,
            target: ExtendedCampaignTarget::YieldSeeker,
            distributables: None,
            apr: Some(response.apr.0 * 100.0 + 12.0),
            usd_tvl: Some(response.tvl.0),
            specification: None,
            accounts_incentivized: None,
            opportunities_amount: None,
            has_kpi: None,
        })
    }

    pub async fn fetch_campaigns(
        &self,
        chain_types: Option<Vec<ChainType>>,
        chain_ids: Option<Vec<i32>>,
        statuses: Option<Vec<CampaignStatus>>,
        tvl_range: Option<(f64, f64)>,
    ) -> anyhow::Result<PaginatedData<Campaign>> {
        if let Some(campaign) = self.cache.get(&CACHE_KEY).await {
            let mut filtered_campaigns = vec![];

            if self.filter_campaign(
                &campaign,
                chain_types.as_ref(),
                chain_ids.as_ref(),
                statuses.as_ref(),
                tvl_range,
            ) {
                filtered_campaigns.push(campaign);
            }

            return Ok(PaginatedData {
                total_items: filtered_campaigns.len() as i64,
                campaigns: filtered_campaigns,
            });
        }

        let campaign = self
            .fetch_campaign_uncached()
            .await
            .context("Could not fetch campaign from YielfSeeker API")?;

        self.cache.insert(CACHE_KEY, campaign.clone()).await;

        let mut filtered_campaigns = vec![];
        if self.filter_campaign(
            &campaign,
            chain_types.as_ref(),
            chain_ids.as_ref(),
            statuses.as_ref(),
            tvl_range,
        ) {
            filtered_campaigns.push(campaign);
        }

        let campaigns = PaginatedData {
            total_items: filtered_campaigns.len() as i64,
            campaigns: filtered_campaigns,
        };

        Ok(campaigns)
    }

    pub async fn fetch_campaign_by_id(&self, id: String) -> anyhow::Result<Option<Campaign>> {
        if let Some(campaign) = self.cache.get(&CACHE_KEY).await
            && campaign.id == id
        {
            return Ok(Some(campaign));
        }

        let campaign = self
            .fetch_campaign_uncached()
            .await
            .context("Could not fetch campaign from YielfSeeker API")?;

        self.cache.insert(CACHE_KEY, campaign.clone()).await;

        if campaign.id == id {
            Ok(Some(campaign))
        } else {
            Ok(None)
        }
    }

    pub async fn fetch_projects(&self) -> anyhow::Result<Vec<Project>> {
        let mut out: HashMap<String, Project> = HashMap::new();
        let slug: String = "yield-seeker".into();
        let entry = out.entry(slug.clone()).or_insert(Project {
            slug,
            ..Default::default()
        });
        let entry = entry.campaigns.entry(ChainType::Evm).or_default();
        entry.total += 1;
        entry.active += 1;
        Ok(out.into_values().collect())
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

//     #[tokio::test]
//     pub async fn test_fetch_yield_seeker_campaigns() {
//         let client = YieldSeekerApiClient::new(Duration::from_secs(5)).unwrap();
//         let campaigns = client
//             .fetch_campaigns(None, None, None, None)
//             .await
//             .unwrap();
//         println!("{:?}", campaigns);
//     }

//     #[tokio::test]
//     pub async fn test_fetch_yield_seeker_club_campaign_by_id() {
//         let client = YieldSeekerApiClient::new(Duration::from_secs(5)).unwrap();
//         let campaign = client.fetch_campaign_by_id("foo".into()).await.unwrap();
//         println!("By WRONG id: {campaign:?}");
//         let campaign = client
//             .fetch_campaign_by_id("yield-seeker".into())
//             .await
//             .unwrap();
//         println!("By RIGHT id: {campaign:?}");
//     }

//     #[tokio::test]
//     pub async fn test_fetch_yield_seeker_projects() {
//         let client = YieldSeekerApiClient::new(Duration::from_secs(5)).unwrap();
//         let projects = client.fetch_projects().await.unwrap();
//         println!("{:?}", projects);
//     }
// }
