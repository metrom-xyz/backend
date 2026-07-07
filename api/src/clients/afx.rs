use std::time::Duration;

use anyhow::Context;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use metrom_commons::{
    clients::{RetryableReqwestClient, get_retryable_http_client},
    types::chain_type::ChainType,
};
use moka::future::Cache;
use serde::Deserialize;

use crate::{
    db::campaigns::{Campaign, CampaignStatus, ExtendedCampaignTarget, PaginatedData},
    routes::v2::projects::Project,
};

const TIMEOUT: Duration = Duration::from_secs(5);
const PROJECT_SLUG: &str = "afx-vaults";
const ACTIVE_STATUS: i32 = 1;

#[derive(Deserialize)]
struct AfxResponse {
    data: AfxData,
}

#[derive(Deserialize)]
struct AfxData {
    vaults: Vec<AfxVault>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AfxVault {
    vault_address: String,
    vault_name: String,
    management_fee_bps: Option<i64>,
    apr: Option<f64>,
    tvl: Option<f64>,
    status: i32,
    age_days: Option<i64>,
}

pub struct AfxApiClient {
    url: String,
    proxy_secret: String,
    client: RetryableReqwestClient,
    chain_id: i32,
    all_campaigns_cache: Cache<u8, Vec<Campaign>>,
    single_campaigns_cache: Cache<String, Campaign>,
}

impl AfxApiClient {
    pub fn new(
        url: String,
        proxy_secret: String,
        chain_id: i32,
        cache_ttl: Duration,
    ) -> Result<Self, reqwest_middleware::reqwest::Error> {
        Ok(Self {
            url,
            proxy_secret,
            client: get_retryable_http_client(TIMEOUT)?,
            chain_id,
            all_campaigns_cache: Cache::builder().time_to_live(cache_ttl).build(),
            single_campaigns_cache: Cache::builder().time_to_live(cache_ttl).build(),
        })
    }

    async fn fetch_all_vaults(&self) -> anyhow::Result<Vec<AfxVault>> {
        let response = self
            .client
            .get(self.url.clone())
            .header("x-proxy-secret", &self.proxy_secret)
            .send()
            .await
            .context("Could not fetch AFX vaults")?;

        let status = response.status();
        let body = response
            .text()
            .await
            .context("Could not read AFX vaults response body")?;

        if !status.is_success() {
            let snippet: String = body.chars().take(500).collect();
            anyhow::bail!("AFX vault list returned HTTP {status}: {snippet}");
        }

        let response: AfxResponse = serde_json::from_str(&body).with_context(|| {
            let snippet: String = body.chars().take(500).collect();
            format!("Could not deserialize AFX vaults; body was: {snippet}")
        })?;

        Ok(response.data.vaults)
    }

    pub async fn fetch_vaults_as_campaigns(
        &self,
        chain_types: Option<Vec<ChainType>>,
        chain_ids: Option<Vec<i32>>,
        statuses: Option<Vec<CampaignStatus>>,
        tvl_range: Option<(f64, f64)>,
    ) -> anyhow::Result<PaginatedData<Campaign>> {
        let campaigns = if let Some(campaigns) = self.all_campaigns_cache.get(&1).await {
            campaigns
        } else {
            let vaults = self
                .fetch_all_vaults()
                .await
                .context("Could not fetch all AFX vaults")?;

            let mut campaigns = vec![];
            for vault in vaults {
                if let Some(campaign) = self.vault_to_campaign(vault) {
                    self.single_campaigns_cache
                        .insert(campaign.id.clone(), campaign.clone())
                        .await;
                    campaigns.push(campaign);
                }
            }

            self.all_campaigns_cache.insert(1, campaigns.clone()).await;
            campaigns
        };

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

        Ok(PaginatedData {
            total_items: filtered_campaigns.len() as i64,
            campaigns: filtered_campaigns,
        })
    }

    pub async fn fetch_vault_as_campaign_by_id(
        &self,
        id: String,
    ) -> anyhow::Result<Option<Campaign>> {
        if let Some(campaign) = self.single_campaigns_cache.get(&id).await {
            return Ok(Some(campaign));
        }

        let vault_address = id
            .strip_prefix("afx-")
            .context("Could not strip prefix from AFX campaign id")?;

        let vaults = self
            .fetch_all_vaults()
            .await
            .context("Could not fetch all AFX vaults")?;

        for vault in vaults {
            if vault.vault_address.eq_ignore_ascii_case(vault_address) {
                return Ok(self.vault_to_campaign(vault));
            }
        }

        Ok(None)
    }

    pub async fn fetch_projects(&self) -> anyhow::Result<Vec<Project>> {
        let vaults = self
            .fetch_all_vaults()
            .await
            .context("Could not fetch all AFX vaults")?;

        let now = Utc::now().naive_local();
        let mut project = Project {
            slug: PROJECT_SLUG.to_string(),
            ..Default::default()
        };
        let counts = project.campaigns.entry(ChainType::Evm).or_default();
        for vault in vaults {
            let Some(campaign) = self.vault_to_campaign(vault) else {
                continue;
            };
            counts.total += 1;
            if campaign.from <= now && campaign.to >= now {
                counts.active += 1;
            }
        }

        if counts.total == 0 {
            return Ok(vec![]);
        }

        Ok(vec![project])
    }

    fn vault_to_campaign(&self, vault: AfxVault) -> Option<Campaign> {
        let active = vault.status == ACTIVE_STATUS;

        // The vault list carries no start/end; treat the vault's age as its
        // start and — while active — run it open-ended. A closed vault collapses
        // to an already-expired window.
        let from =
            Utc::now().naive_utc() - ChronoDuration::days(vault.age_days.unwrap_or(0).max(0));
        let to = if active {
            DateTime::from_timestamp(i32::MAX as i64, 0)
                .unwrap()
                .naive_utc()
        } else {
            from
        };

        Some(Campaign {
            chain_type: ChainType::Evm,
            chain_id: self.chain_id,
            id: format!("afx-{}", vault.vault_address),
            from,
            to,
            created_at: from,
            updated_at: None,
            snapshotted_at: None,
            target: ExtendedCampaignTarget::Afx {
                vault_address: vault.vault_address,
                name: vault.vault_name,
                management_fee: vault.management_fee_bps.map(|bps| bps as f64 / 10_000.0),
            },
            distributables: None,
            apr: if active { vault.apr } else { None },
            usd_tvl: if active { vault.tvl } else { None },
            specification: None,
            accounts_incentivized: None,
            opportunities_amount: None,
            has_kpi: None,
        })
    }

    fn filter_campaign(
        &self,
        campaign: &Campaign,
        chain_types: Option<&Vec<ChainType>>,
        chain_ids: Option<&Vec<i32>>,
        statuses: Option<&Vec<CampaignStatus>>,
        tvl_range: Option<(f64, f64)>,
    ) -> bool {
        if chain_types.is_some_and(|chain_types| !chain_types.contains(&campaign.chain_type)) {
            return false;
        }

        if chain_ids.is_some_and(|chain_ids| !chain_ids.contains(&campaign.chain_id)) {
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

// uncomment this for a quick live-fetch smoke test (hits the AFX API)
// uncomment this for a quick live-fetch smoke test (hits the AFX API)
// #[cfg(test)]
// mod test {
//     use super::*;
//
//     #[tokio::test]
//     async fn test_fetch_afx_vaults() {
//         let client = AfxApiClient::new(999999, Duration::from_secs(5)).unwrap();
//
//         let vaults = client.fetch_all_vaults().await.unwrap();
//         assert!(!vaults.is_empty(), "AFX API returned no vaults");
//         println!("fetched {} raw vaults", vaults.len());
//
//         let campaigns = client
//             .fetch_vaults_as_campaigns(None, None, None, None)
//             .await
//             .unwrap();
//         assert!(campaigns.total_items > 0, "no vaults mapped to campaigns");
//         println!("mapped {} campaigns", campaigns.total_items);
//         println!("first: {:?}", campaigns.campaigns.first());
//
//         let projects = client.fetch_projects().await.unwrap();
//         println!("projects: {projects:?}");
//     }
// }
