use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU32,
    sync::Arc,
};

use chrono::{DateTime, Utc};
use governor::{
    clock::{QuantaClock, QuantaInstant},
    middleware::NoOpMiddleware,
    state::{InMemoryState, NotKeyed},
    Quota, RateLimiter,
};
use graphql_client::reqwest::post_graphql;
use metrom_commons::{
    traits::Zero,
    types::{
        Address, AddressFromBytesError, BigUint, BigUintFromBigIntError, Bytes32,
        Bytes32FromBytesError, Bytes32FromStringError,
    },
};
use num_traits::ToPrimitive;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::{
    queries::{
        sorted_paginated_campaigns, whitelisted_reward_tokens, SortedPaginatedCampaigns,
        WhitelistedRewardTokens,
    },
    SubgraphClientError,
};
use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_TIMEOUT},
    types::Token,
};

pub type CampaignsOrderDirection = sorted_paginated_campaigns::OrderDirection;
pub type CampaignsOrderBy = sorted_paginated_campaigns::Campaign_orderBy;

pub struct SubgraphReward {
    pub amount: BigUint,
    pub claimed: BigUint,
    pub recovered: BigUint,
    pub remaining: BigUint,
    pub address: Address,
    pub symbol: String,
    pub name: String,
    pub decimals: u32,
}

pub struct SubgraphCampaign {
    pub id: Bytes32,
    pub created_at: DateTime<Utc>,
    pub owner: Address,
    pub pending_owner: Address,
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub chain_id: u32,
    pub pool: Address,
    pub specification: Bytes32,
    pub root: Bytes32,
    pub data: Bytes32,
    pub rewards: Vec<SubgraphReward>,
}

pub struct SubgraphWhitelistedRewardToken {
    pub token: Token,
    pub minimum_rate: BigUint,
}

#[derive(Serialize)]
pub struct GraphQLQuery {
    pub query: String,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SubgraphClaimedByAccount {
    pub amount: BigUint,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SubgraphRewardToken {
    pub address: Address,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SubgraphClaimedReward {
    pub token: SubgraphRewardToken,
    pub claimed_by_account: Vec<SubgraphClaimedByAccount>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SubgraphClaimedRewardByAccount {
    pub rewards: Vec<SubgraphClaimedReward>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SubgraphClaimedRewardsByCampaignAndAccountResponse {
    pub data: HashMap<String, SubgraphClaimedRewardByAccount>,
}

#[derive(Error, Debug)]
pub enum FetchSortedPaginatedCampaignsError {
    #[error("Network error")]
    Network(#[source] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("Inconsistent Metroms amount {0} in in GraphQL response")]
    InconsistentMetroms(usize),
    #[error("Could not convert bigint to usize")]
    ConvertUsize,
    #[error("Could not convert bigint to biguint")]
    ConvertBigUint(#[source] BigUintFromBigIntError),
    #[error("Could not convert bytes to address")]
    ConvertAddress(#[source] AddressFromBytesError),
    #[error("Could not convert bytes to bytes32")]
    ConvertBytes32(#[source] Bytes32FromBytesError),
    #[error("Could not convert biguint to i64")]
    ConvertI64,
    #[error("Could not convert biguint to u32")]
    ConvertU32,
    #[error("Could not build date time from timestamp")]
    BuildDateTime,
}

#[derive(Error, Debug)]
pub enum FetchWhitelistedRewardTokensError {
    #[error("Network error")]
    Network(#[source] reqwest::Error),
    #[error("Errors in GraphQL response: {0:#?}")]
    Errors(Vec<graphql_client::Error>),
    #[error("No data in GraphQL response")]
    NoData,
    #[error("Could not convert bytes to address")]
    ConvertAddress(#[source] AddressFromBytesError),
    #[error("Could not convert bigint to biguint")]
    ConvertBigUint(#[source] BigUintFromBigIntError),
    #[error("Could not convert biguint to u32")]
    ConvertU32,
}

#[derive(Error, Debug)]
pub enum FetchClaimedRewardsByCampaignAndAccount {
    #[error("Network error")]
    Network(#[source] reqwest::Error),
    #[error("Could not deserialize response")]
    Deserialize(#[source] reqwest::Error),
    #[error("Could not parse campaign id")]
    ParseCampaignId(#[source] Bytes32FromStringError),
}

pub struct MetromSubgraphClient {
    url: reqwest::Url,
    inner: Arc<reqwest::Client>,
    rate_limiter:
        Arc<RateLimiter<NotKeyed, InMemoryState, QuantaClock, NoOpMiddleware<QuantaInstant>>>,
}

impl MetromSubgraphClient {
    pub fn new<U: reqwest::IntoUrl>(url: U) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            inner: Arc::new(
                reqwest::Client::builder()
                    .timeout(SUBGRAPH_TIMEOUT)
                    .build()
                    .map_err(|err| SubgraphClientError::InnerClient(err))?,
            ),
            url: url
                .into_url()
                .map_err(|err| SubgraphClientError::Url(err))?,
            rate_limiter: Arc::new(RateLimiter::direct(Quota::per_second(
                NonZeroU32::new(SUBGRAPH_MAX_RPS).unwrap(),
            ))),
        })
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_sorted_paginated_campaigns(
        &self,
        page_number: usize,
        page_size: usize,
        order_by: CampaignsOrderBy,
        order_direction: CampaignsOrderDirection,
    ) -> Result<(usize, Vec<SubgraphCampaign>), FetchSortedPaginatedCampaignsError> {
        self.rate_limiter.until_ready().await;

        let response = post_graphql::<SortedPaginatedCampaigns, _>(
            &self.inner,
            self.url.clone(),
            sorted_paginated_campaigns::Variables {
                limit: page_size as i64,
                skip: (page_number * page_size) as i64,
                order_by,
                order_direction,
            },
        )
        .await
        .map_err(|err| FetchSortedPaginatedCampaignsError::Network(err))?;

        if let Some(errors) = response.errors {
            Err(FetchSortedPaginatedCampaignsError::Errors(errors))?;
        }

        let raw_data = response
            .data
            .ok_or(FetchSortedPaginatedCampaignsError::NoData)?;

        let raw_metroms = raw_data.metroms;
        let raw_campaigns = raw_data.campaigns;

        let raw_metroms_len = raw_metroms.len();
        if raw_metroms_len != 1 {
            Err(FetchSortedPaginatedCampaignsError::InconsistentMetroms(
                raw_metroms_len,
            ))?
        }

        let campaigns_amount = raw_metroms
            .first()
            .unwrap()
            .campaigns_amount
            .to_usize()
            .ok_or(FetchSortedPaginatedCampaignsError::ConvertUsize)?;

        let mut campaigns = vec![];
        for raw_campaign in raw_campaigns.into_iter() {
            let mut rewards = vec![];
            for wrapped_raw_reward in raw_campaign.rewards.into_iter() {
                let amount: BigUint = wrapped_raw_reward
                    .amount
                    .try_into()
                    .map_err(FetchSortedPaginatedCampaignsError::ConvertBigUint)?;
                let claimed: BigUint = wrapped_raw_reward
                    .claimed
                    .try_into()
                    .map_err(FetchSortedPaginatedCampaignsError::ConvertBigUint)?;
                let recovered: BigUint = wrapped_raw_reward
                    .recovered
                    .try_into()
                    .map_err(FetchSortedPaginatedCampaignsError::ConvertBigUint)?;
                let remaining = amount.clone() - claimed.clone() - recovered.clone();

                rewards.push(SubgraphReward {
                    amount,
                    claimed,
                    recovered,
                    remaining,
                    address: wrapped_raw_reward
                        .token
                        .address
                        .try_into()
                        .map_err(FetchSortedPaginatedCampaignsError::ConvertAddress)?,
                    symbol: wrapped_raw_reward.token.symbol,
                    name: wrapped_raw_reward.token.name,
                    decimals: wrapped_raw_reward
                        .token
                        .decimals
                        .to_u32()
                        .ok_or(FetchSortedPaginatedCampaignsError::ConvertU32)?,
                });
            }

            campaigns.push(SubgraphCampaign {
                id: raw_campaign
                    .id
                    .try_into()
                    .map_err(FetchSortedPaginatedCampaignsError::ConvertBytes32)?,
                created_at: DateTime::from_timestamp(
                    raw_campaign
                        .creation_timestamp
                        .to_i64()
                        .ok_or(FetchSortedPaginatedCampaignsError::ConvertI64)?,
                    0,
                )
                .ok_or(FetchSortedPaginatedCampaignsError::BuildDateTime)?,
                owner: raw_campaign
                    .owner
                    .try_into()
                    .map_err(FetchSortedPaginatedCampaignsError::ConvertAddress)?,
                pending_owner: raw_campaign
                    .pending_owner
                    .try_into()
                    .map_err(FetchSortedPaginatedCampaignsError::ConvertAddress)?,
                from: DateTime::from_timestamp(
                    raw_campaign
                        .from
                        .to_i64()
                        .ok_or(FetchSortedPaginatedCampaignsError::ConvertI64)?,
                    0,
                )
                .ok_or(FetchSortedPaginatedCampaignsError::BuildDateTime)?,
                to: DateTime::from_timestamp(
                    raw_campaign
                        .to
                        .to_i64()
                        .ok_or(FetchSortedPaginatedCampaignsError::ConvertI64)?,
                    0,
                )
                .ok_or(FetchSortedPaginatedCampaignsError::BuildDateTime)?,
                chain_id: raw_campaign
                    .chain_id
                    .to_u32()
                    .ok_or(FetchSortedPaginatedCampaignsError::ConvertU32)?,
                pool: raw_campaign
                    .pool
                    .try_into()
                    .map_err(FetchSortedPaginatedCampaignsError::ConvertAddress)?,
                specification: raw_campaign
                    .specification
                    .try_into()
                    .map_err(FetchSortedPaginatedCampaignsError::ConvertBytes32)?,
                root: raw_campaign
                    .root
                    .try_into()
                    .map_err(FetchSortedPaginatedCampaignsError::ConvertBytes32)?,
                data: raw_campaign
                    .data
                    .try_into()
                    .map_err(FetchSortedPaginatedCampaignsError::ConvertBytes32)?,
                rewards,
            })
        }

        Ok((campaigns_amount, campaigns))
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_claimed_rewards_by_campaign_and_account(
        &self,
        bundles: HashSet<(Bytes32, Address)>,
    ) -> Result<HashMap<Bytes32, HashMap<Address, BigUint>>, FetchClaimedRewardsByCampaignAndAccount>
    {
        if bundles.is_empty() {
            return Ok(HashMap::new());
        }

        let body = bundles
            .into_iter()
            .map(|(campaign_id, account)| {
                format!(
                    "id_{campaign_id}: campaign(id: \"{campaign_id}\") {{
                        rewards {{
                            token {{
                                address: id
                            }}
                            claimedByAccount(where: {{ account: \"{account}\" }}) {{
                                amount
                            }}
                        }}
                    }}"
                )
            })
            .collect::<String>();
        let query = format!("query ClaimedRewardsInCampaignByAccount {{ {body} }}");

        self.rate_limiter.until_ready().await;

        let response = self
            .inner
            .post(self.url.clone())
            .json(&GraphQLQuery { query })
            .send()
            .await
            .map_err(FetchClaimedRewardsByCampaignAndAccount::Network)?
            .json::<SubgraphClaimedRewardsByCampaignAndAccountResponse>()
            .await
            .map_err(FetchClaimedRewardsByCampaignAndAccount::Deserialize)?;

        let mut out = HashMap::<Bytes32, HashMap<Address, BigUint>>::new();
        for (campaign_id_with_prefix, campaign_data) in response.data.into_iter() {
            let campaign_id = campaign_id_with_prefix
                .replace("id_", "")
                .parse::<Bytes32>()
                .map_err(FetchClaimedRewardsByCampaignAndAccount::ParseCampaignId)?;

            for reward in campaign_data.rewards.into_iter() {
                for claimed_by_account in reward.claimed_by_account.into_iter() {
                    let claimed_reward_amount = out
                        .entry(campaign_id.clone())
                        .or_default()
                        .entry(reward.token.address)
                        .or_insert(BigUint::zero());
                    *claimed_reward_amount += claimed_by_account.amount;
                }
            }
        }

        Ok(out)
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_whitelisted_reward_tokens(
        &self,
    ) -> Result<Vec<SubgraphWhitelistedRewardToken>, FetchWhitelistedRewardTokensError> {
        self.rate_limiter.until_ready().await;

        let response = post_graphql::<WhitelistedRewardTokens, _>(
            &self.inner,
            self.url.clone(),
            whitelisted_reward_tokens::Variables {},
        )
        .await
        .map_err(|err| FetchWhitelistedRewardTokensError::Network(err))?;

        if let Some(errors) = response.errors {
            Err(FetchWhitelistedRewardTokensError::Errors(errors))?;
        }

        let raw_data = response
            .data
            .ok_or(FetchWhitelistedRewardTokensError::NoData)?;

        let raw_whitelisted_reward_tokens = raw_data.whitelisted_reward_tokens;

        let mut whitelisted_reward_tokens = vec![];
        for raw_whitelisted_reward_token in raw_whitelisted_reward_tokens.into_iter() {
            whitelisted_reward_tokens.push(SubgraphWhitelistedRewardToken {
                token: Token {
                    address: raw_whitelisted_reward_token
                        .token
                        .address
                        .try_into()
                        .map_err(FetchWhitelistedRewardTokensError::ConvertAddress)?,
                    symbol: raw_whitelisted_reward_token.token.symbol,
                    name: raw_whitelisted_reward_token.token.name,
                    decimals: raw_whitelisted_reward_token
                        .token
                        .decimals
                        .to_u32()
                        .ok_or(FetchWhitelistedRewardTokensError::ConvertU32)?,
                },
                minimum_rate: raw_whitelisted_reward_token
                    .minimum_rate
                    .try_into()
                    .map_err(FetchWhitelistedRewardTokensError::ConvertBigUint)?,
            });
        }

        Ok(whitelisted_reward_tokens)
    }
}
