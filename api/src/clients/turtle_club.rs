use std::{collections::HashMap, i64, time::Duration};

use anyhow::Context;
use chrono::DateTime;
use metrom_commons::clients::{RetryableReqwestClient, get_retryable_http_client};
use serde::Deserialize;

use crate::{
    db::campaigns::{
        Campaign, Distributables, DynamicPoints, ExtendedCampaignTarget, PaginatedCampaigns,
    },
    types::config::ChainTypeAndId,
};

// TODO: the following code only fetches Katana campaigns.
// Make sure this also works for all other Turtle Club campaigns

// TODO: implement single vault data fetching

const URL: &str = "https://api.turtle.xyz";
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleClubVaultIncentive {
    daily_reward_rate: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleClubVaultConfig {
    incentives: Vec<TurtleClubVaultIncentive>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleClubToken {
    chain: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleClubTokens {
    tokens: Option<Vec<TurtleClubToken>>,
}

#[derive(Deserialize)]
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleClubCampaignAndVaults {
    name: String,
    icon_url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurtleClubCampaignResponse {
    campaign: TurtleClubCampaignAndVaults,
    vaults: Vec<TurtleClubVault>,
}

pub struct TurtleClubApiClient {
    client: RetryableReqwestClient,
    chain_slugs_to_type_and_id: HashMap<String, ChainTypeAndId>,
}

impl TurtleClubApiClient {
    pub fn new(
        chain_slugs_to_type_and_id: HashMap<String, ChainTypeAndId>,
    ) -> Result<Self, reqwest::Error> {
        get_retryable_http_client(TIMEOUT).map(|client| Self {
            client,
            chain_slugs_to_type_and_id,
        })
    }

    pub async fn fetch_campaigns(&self) -> anyhow::Result<PaginatedCampaigns> {
        let response: TurtleClubCampaignResponse = self
            .client
            .get(format!("{URL}/turtle/campaigns/katana"))
            .send()
            .await
            .context("Could not fetch Katana campaigns")?
            .json()
            .await
            .context("Could not deserialize Katana campaigns")?;

        let mut total_items = 0;
        let mut campaigns = vec![];

        for mut vault in response.vaults {
            let tokens = vault.earn_config.tokens;
            if tokens.is_none() {
                continue;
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
                None => continue,
            };

            let config = vault
                .rest
                .remove(&format!("{}CampaignConfig", response.campaign.name));
            if config.is_none() {
                continue;
            }

            let config: TurtleClubVaultConfig = serde_json::from_value(config.unwrap())
                .context("Could not deserialize dynamic vault config data")?;

            let mut daily_per_1k = 0.0;
            for incentive in config.incentives {
                if let Some(daily_reward_rate) = incentive.daily_reward_rate {
                    daily_per_1k += daily_reward_rate;
                }
            }

            campaigns.push(Campaign {
                chain_type: *chain_type,
                chain_id: *chain_id,
                id: format!("katana-{}", vault.id),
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
                created_at: DateTime::from_timestamp(
                    if vault.deposit_disabled {
                        0
                    } else {
                        i32::MAX as i64
                    },
                    0,
                )
                .unwrap()
                .naive_utc(),
                updated_at: None,
                snapshotted_at: None,
                target: ExtendedCampaignTarget::KatanaVault {
                    id: vault.id,
                    name: vault.name,
                    description: vault.description,
                    campaign_icon_url: response.campaign.icon_url.clone(),
                    vault_icon_url: vault.icon_url,
                },
                distributables: Distributables::DynamicPoints(DynamicPoints {
                    daily_per_1k: if vault.deposit_disabled {
                        None
                    } else {
                        Some(daily_per_1k)
                    },
                    distribution_interval_seconds: None,
                }),
                apr: None,
                usd_tvl: if vault.deposit_disabled {
                    None
                } else {
                    Some(vault.tvl_usd)
                },
                specification: None,
            });

            total_items += 1;
        }

        Ok(PaginatedCampaigns {
            total_items,
            campaigns,
        })
    }
}

// TODO: uncomment this for a quick test
// #[cfg(test)]
// mod test {
//     use std::collections::HashMap;

//     use metrom_commons::types::chain_type::ChainType;

//     use crate::{clients::turtle_club::TurtleClubApiClient, types::config::ChainTypeAndId};

//     #[tokio::test]
//     pub async fn test_fetch_katana_campaigns() {
//         let mut supported_chains = HashMap::new();
//         supported_chains.insert(
//             "katana".to_string(),
//             ChainTypeAndId {
//                 chain_type: ChainType::Evm,
//                 chain_id: 747474,
//             },
//         );

//         let client = TurtleClubApiClient::new(supported_chains).unwrap();
//         let campaigns = client.fetch_campaigns().await.unwrap();
//     }
// }
