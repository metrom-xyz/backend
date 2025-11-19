use std::{collections::HashMap, i64, time::Duration};

use anyhow::Context;
use chrono::{DateTime, Utc};
use futures::{StreamExt, stream::FuturesUnordered};
use metrom_commons::{
    clients::{RetryableReqwestClient, get_retryable_http_client},
    types::chain_type::ChainType,
};
use moka::future::Cache;
use serde::Deserialize;

use crate::{
    db::campaigns::{
        Campaign, CampaignStatus, Distributables, DynamicPoints, ExtendedCampaignTarget,
        PaginatedCampaigns,
    },
    types::config::ChainTypeAndId,
};

const URL: &str = "https://api.turtle.xyz";
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleClubVaultIncentive {
    daily_reward_rate: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleClubVaultConfig {
    incentives: Vec<TurtleClubVaultIncentive>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleClubToken {
    chain: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleClubTokens {
    tokens: Option<Vec<TurtleClubToken>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleClubVault {
    id: String,
    name: String,
    description: String,
    icon_url: String,
    #[serde(rename = "tvlUSD")]
    tvl_usd: f64,
    deposit_disabled: bool,
    earn_config: TurtleClubTokens,
    #[serde(flatten)]
    rest: HashMap<String, serde_json::Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleClubCampaignAndVaults {
    id: String,
    name: String,
    icon_url: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleClubCampaignResponse {
    campaign: TurtleClubCampaignAndVaults,
    vaults: Vec<TurtleClubVault>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleClubWrappedCampaignName {
    name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleClubWrappedCampaign {
    campaign: TurtleClubWrappedCampaignName,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleClubCampaignsResponse {
    campaigns: Vec<TurtleClubWrappedCampaign>,
}

pub struct TurtleClubApiClient {
    client: RetryableReqwestClient,
    chain_slugs_to_type_and_id: HashMap<String, ChainTypeAndId>,
    cache: Cache<u8, PaginatedCampaigns>,
}

impl TurtleClubApiClient {
    pub fn new(
        chain_slugs_to_type_and_id: HashMap<String, ChainTypeAndId>,
        cache_ttl: Duration,
    ) -> Result<Self, reqwest::Error> {
        Ok(Self {
            client: get_retryable_http_client(TIMEOUT)?,
            chain_slugs_to_type_and_id,
            cache: Cache::builder().time_to_live(cache_ttl).build(),
        })
    }

    pub async fn fetch_vaults_as_campaigns(
        &self,
        chain_types: Option<Vec<ChainType>>,
        chain_ids: Option<Vec<i32>>,
        statuses: Option<Vec<CampaignStatus>>,
        tvl_range: Option<(f64, f64)>,
    ) -> anyhow::Result<PaginatedCampaigns> {
        if let Some(campaigns) = self.cache.get(&1).await {
            return Ok(campaigns);
        }

        let response: TurtleClubCampaignsResponse = self
            .client
            .get(format!("{URL}/turtle/campaigns"))
            .send()
            .await
            .context("Could not fetch Katana campaigns")?
            .json()
            .await
            .context("Could not deserialize Katana campaigns")?;

        let mut futures: FuturesUnordered<_> = response
            .campaigns
            .into_iter()
            .map(|wrapped_campaign| {
                self.fetch_vaults_by_name(
                    wrapped_campaign.campaign.name,
                    chain_types.clone(),
                    chain_ids.clone(),
                    statuses.clone(),
                    tvl_range,
                )
            })
            .collect();

        let mut campaigns = PaginatedCampaigns {
            total_items: 0,
            campaigns: vec![],
        };

        while let Some(result) = futures.next().await {
            let campaigns_by_name = result.context("Could not fetch campaigns by name")?;
            campaigns.total_items += campaigns_by_name.len() as i64;
            campaigns.campaigns.extend(campaigns_by_name);
        }

        self.cache.insert(1, campaigns.clone()).await;

        Ok(campaigns)
    }

    pub async fn fetch_vaults_by_name(
        &self,
        name: String,
        chain_types: Option<Vec<ChainType>>,
        chain_ids: Option<Vec<i32>>,
        statuses: Option<Vec<CampaignStatus>>,
        tvl_range: Option<(f64, f64)>,
    ) -> anyhow::Result<Vec<Campaign>> {
        let response: TurtleClubCampaignResponse = self
            .client
            .get(format!("{URL}/turtle/campaigns/{name}"))
            .send()
            .await
            .with_context(|| format!("Could not fetch {name} campaigns"))?
            .json()
            .await
            .with_context(|| format!("Could not deserialize {name} campaigns"))?;

        let mut campaigns = vec![];

        for vault in response.vaults {
            let vault_id = vault.id.clone();
            if let Some(campaign) = self
                .vault_to_campaign(&response.campaign, vault)
                .with_context(|| {
                    format!("Could not convert vault with id {vault_id} to campaign",)
                })?
            {
                if chain_types
                    .as_ref()
                    .is_some_and(|chain_types| !chain_types.contains(&campaign.chain_type))
                {
                    continue;
                }

                if chain_ids
                    .as_ref()
                    .is_some_and(|chain_ids| !chain_ids.contains(&campaign.chain_id))
                {
                    continue;
                }

                if let Some(ref statuses) = statuses {
                    let now = Utc::now().naive_utc();

                    let matches_status = statuses.iter().any(|status| match status {
                        CampaignStatus::Upcoming => now < campaign.from,
                        CampaignStatus::Active => now >= campaign.from && now <= campaign.to,
                        CampaignStatus::Expired => now > campaign.to,
                    });

                    if !matches_status {
                        continue;
                    }
                }

                if let Some((from_tvl, to_tvl)) = tvl_range
                    && campaign
                        .usd_tvl
                        .is_none_or(|usd_tvl| usd_tvl < from_tvl || usd_tvl > to_tvl)
                {
                    continue;
                }

                campaigns.push(campaign);
            }
        }

        Ok(campaigns)
    }

    pub async fn fetch_vault_as_campaign_by_id(
        &self,
        id: String,
    ) -> anyhow::Result<Option<Campaign>> {
        let id = id
            .strip_prefix("turtle-club-")
            .context("Could not strip prefix from id")?;

        let (name, vault_id) = id
            .split_once('-')
            .with_context(|| format!("Invalid Turtle Club campaign id {id} passed"))?;

        let response: TurtleClubCampaignResponse = self
            .client
            .get(format!("{URL}/turtle/campaigns/{name}"))
            .send()
            .await
            .with_context(|| format!("Could not fetch {name} campaigns"))?
            .json()
            .await
            .with_context(|| format!("Could not deserialize {name} campaigns"))?;

        for vault in response.vaults {
            if vault.id != vault_id {
                continue;
            }

            if let Some(campaign) = self
                .vault_to_campaign(&response.campaign, vault)
                .with_context(|| {
                    format!("Could not convert vault with id {vault_id} to campaign",)
                })?
            {
                return Ok(Some(campaign));
            }
        }

        Ok(None)
    }

    fn vault_to_campaign(
        &self,
        campaign: &TurtleClubCampaignAndVaults,
        mut vault: TurtleClubVault,
    ) -> anyhow::Result<Option<Campaign>> {
        let tokens = vault.earn_config.tokens;
        if tokens.is_none() {
            return Ok(None);
        }
        let tokens = tokens.unwrap();

        let ChainTypeAndId {
            chain_type,
            chain_id,
        } = match tokens
            .first()
            .and_then(|token| self.chain_slugs_to_type_and_id.get(&token.chain))
        {
            Some(chain_type_and_id) => chain_type_and_id,
            None => return Ok(None),
        };

        let config = vault
            .rest
            .remove(&format!("{}CampaignConfig", campaign.name));
        if config.is_none() {
            return Ok(None);
        }

        let config: TurtleClubVaultConfig = serde_json::from_value(config.unwrap())
            .context("Could not deserialize dynamic vault config data")?;

        let mut daily_per_1k = 0.0;
        for incentive in config.incentives {
            if let Some(daily_reward_rate) = incentive.daily_reward_rate {
                daily_per_1k += daily_reward_rate;
            }
        }

        Ok(Some(Campaign {
            chain_type: *chain_type,
            chain_id: *chain_id,
            id: format!("turtle-club-{}-{}", campaign.name, vault.id),
            from: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            to: DateTime::from_timestamp(
                if vault.deposit_disabled {
                    0
                } else {
                    i32::MAX as i64
                },
                0,
            )
            .unwrap()
            .naive_utc(),
            created_at: DateTime::from_timestamp(0, 0).unwrap().naive_utc(),
            updated_at: None,
            snapshotted_at: None,
            target: ExtendedCampaignTarget::TurtleClub {
                id: vault.id,
                campaign_id: campaign.id.clone(),
                name: vault.name,
                description: vault.description,
                campaign_icon_url: campaign.icon_url.clone(),
                vault_icon_url: vault.icon_url,
            },
            distributables: Distributables::DynamicPoints(DynamicPoints {
                daily_per_1k: if vault.deposit_disabled {
                    None
                } else {
                    Some(daily_per_1k)
                },
                distribution_interval_seconds: None,
                boosting: None,
            }),
            apr: None,
            usd_tvl: if vault.deposit_disabled {
                None
            } else {
                Some(vault.tvl_usd)
            },
            specification: None,
        }))
    }
}

// uncomment this for a quick test
// #[cfg(test)]
// mod test {
//     use std::{collections::HashMap, time::Duration};

//     use metrom_commons::types::chain_type::ChainType;

//     use crate::{clients::turtle_club::TurtleClubApiClient, types::config::ChainTypeAndId};

//     #[tokio::test]
//     pub async fn test_fetch_turtle_club_campaigns() {
//         let mut supported_chains = HashMap::new();
//         supported_chains.insert(
//             "katana".to_string(),
//             ChainTypeAndId {
//                 chain_type: ChainType::Evm,
//                 chain_id: 747474,
//             },
//         );
//         supported_chains.insert(
//             "linea".to_string(),
//             ChainTypeAndId {
//                 chain_type: ChainType::Evm,
//                 chain_id: 59144,
//             },
//         );

//         let client = TurtleClubApiClient::new(supported_chains, Duration::from_secs(5)).unwrap();
//         let campaigns = client.fetch_vaults_as_campaigns().await.unwrap();
//         println!("{}", campaigns.total_items);
//     }

//     #[tokio::test]
//     pub async fn test_fetch_turtle_club_campaign_by_id() {
//         let mut supported_chains = HashMap::new();
//         supported_chains.insert(
//             "katana".to_string(),
//             ChainTypeAndId {
//                 chain_type: ChainType::Evm,
//                 chain_id: 747474,
//             },
//         );
//         supported_chains.insert(
//             "linea".to_string(),
//             ChainTypeAndId {
//                 chain_type: ChainType::Evm,
//                 chain_id: 59144,
//             },
//         );

//         let client = TurtleClubApiClient::new(supported_chains, Duration::from_secs(5)).unwrap();
//         let campaign = client
//             .fetch_vault_as_campaign_by_id(
//                 "turtle-club-katana-883d5621-bd7d-4e7f-adda-6e69307e7dbf".into(),
//             )
//             .await
//             .unwrap();
//         println!("{campaign:?}");
//     }
// }
