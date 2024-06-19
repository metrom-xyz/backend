use std::collections::{HashMap, HashSet};

use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    traits::Zero,
    types::{Address, BigUint, Bytes32, NaiveDateTimeFromBigUintError},
};
use num_traits::ToPrimitive;
use thiserror::Error;

use crate::types::Token;

use super::{metrom_subgraph_schema as schema, SUBGRAPH_MAX_RPS, SUBGRAPH_TIMEOUT};

// sorted paginated campaigns query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: Address,
    pub symbol: String,
    pub name: String,
    pub decimals: BigUint,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Metrom")]
struct Metrom {
    campaigns_amount: BigUint,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Reward")]
struct Reward {
    amount: BigUint,
    claimed: BigUint,
    recovered: BigUint,
    token: SubgraphToken,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Campaign")]
struct Campaign {
    id: Bytes32,
    creation_timestamp: BigUint,
    owner: Address,
    pending_owner: Address,
    from: BigUint,
    to: BigUint,
    pool: Address,
    specification: Bytes32,
    root: Bytes32,
    data: Bytes32,
    rewards: Vec<Reward>,
}

#[derive(cynic::Enum, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "OrderDirection",
    rename_all = "camelCase"
)]
pub enum OrderDirection {
    Asc,
    Desc,
}

#[derive(QueryVariables, Debug)]
struct SortedPaginatedCampaignsVariables {
    limit: i32,
    skip: i32,
    order_direction: OrderDirection,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "Query",
    variables = "SortedPaginatedCampaignsVariables"
)]
struct SortedPaginatedCampaignsQuery {
    metroms: Vec<Metrom>,
    #[arguments(
        first: $limit,
        skip: $skip,
        orderBy: creationTimestamp,
        orderDirection: $order_direction
    )]
    campaigns: Vec<Campaign>,
}

// claimed rewards by campaign and account query structs

#[derive(QueryVariables, Debug)]
struct ClaimedRewardsByCampaignAndAccountVariables {
    campaign_ids: Option<Vec<Bytes32>>,
    account: Option<Address>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Token")]
pub struct ClaimedRewardsByCampaignAndAccountRewardAddress {
    pub id: Address,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "ClaimedByAccount")]
struct ClaimedRewardsByCampaignAndAccountClaimedByAccount {
    amount: BigUint,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "Reward",
    variables = "ClaimedRewardsByCampaignAndAccountVariables"
)]
struct ClaimedRewardsByCampaignAndAccountReward {
    pub token: ClaimedRewardsByCampaignAndAccountRewardAddress,
    #[arguments(where: { account: $account })]
    pub claimed_by_account: Vec<ClaimedRewardsByCampaignAndAccountClaimedByAccount>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "Campaign",
    variables = "ClaimedRewardsByCampaignAndAccountVariables"
)]
struct ClaimedRewardsByCampaignAndAccountCampaign {
    id: Bytes32,
    rewards: Vec<ClaimedRewardsByCampaignAndAccountReward>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "Query",
    variables = "ClaimedRewardsByCampaignAndAccountVariables"
)]
struct ClaimedRewardsByCampaignAndAccountQuery {
    #[arguments(where: { id_in: $campaign_ids })]
    campaigns: Vec<ClaimedRewardsByCampaignAndAccountCampaign>,
}

// whitelisted reward tokens query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "WhitelistedRewardToken")]
struct WhitelistedRewardToken {
    token: SubgraphToken,
    minimum_rate: BigUint,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Query")]
struct WhitelistedRewardTokenQuery {
    whitelisted_reward_tokens: Vec<WhitelistedRewardToken>,
}

// erc20 tokens query structs

#[derive(QueryVariables, Debug)]
struct Erc20TokensVariables {
    addresses: Option<Vec<Address>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "Query",
    variables = "Erc20TokensVariables"
)]
struct Erc20TokensQuery {
    #[arguments(where: { id_in: $addresses })]
    tokens: Vec<SubgraphToken>,
}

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
    pub created_at: NaiveDateTime,
    pub owner: Address,
    pub pending_owner: Address,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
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

#[derive(Error, Debug)]
pub enum FetchSortedPaginatedCampaignsError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("Inconsistent Metroms amount {0} in in GraphQL response")]
    InconsistentMetroms(usize),
    #[error("Could not convert decimals number {0} to u32")]
    ConvertDecimals(BigUint),
    #[error("Error while converting timestamp to date")]
    ConvertTimestamp(NaiveDateTimeFromBigUintError),
}

#[derive(Error, Debug)]
pub enum FetchWhitelistedRewardTokensError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("Could not convert decimals number {0} to u32")]
    ConvertDecimals(BigUint),
}

#[derive(Error, Debug)]
pub enum FetchErc20TokensError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("Could not convert decimals number {0} to u32")]
    ConvertDecimals(BigUint),
}

pub struct MetromSubgraphClient(SubgraphClient);

impl MetromSubgraphClient {
    pub fn new<U: reqwest::IntoUrl>(url: U) -> Result<Self, SubgraphClientError> {
        Ok(Self(SubgraphClient::new(
            url,
            SUBGRAPH_TIMEOUT,
            SUBGRAPH_MAX_RPS,
        )?))
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_sorted_paginated_campaigns(
        &self,
        page_number: usize,
        page_size: usize,
        order_direction: OrderDirection,
    ) -> Result<(BigUint, Vec<SubgraphCampaign>), FetchSortedPaginatedCampaignsError> {
        let response = self
            .0
            .query(SortedPaginatedCampaignsQuery::build(
                SortedPaginatedCampaignsVariables {
                    limit: page_size as i32,
                    skip: (page_number * page_size) as i32,
                    order_direction,
                },
            ))
            .await
            .map_err(FetchSortedPaginatedCampaignsError::Query)?;

        let mut raw_metroms = response.metroms;
        let raw_campaigns = response.campaigns;

        let raw_metroms_len = raw_metroms.len();
        if raw_metroms_len != 1 {
            Err(FetchSortedPaginatedCampaignsError::InconsistentMetroms(
                raw_metroms_len,
            ))?
        }

        let campaigns_amount = raw_metroms.pop().unwrap().campaigns_amount;

        let mut campaigns = vec![];
        for raw_campaign in raw_campaigns.into_iter() {
            let mut rewards = vec![];
            for raw_reward in raw_campaign.rewards.into_iter() {
                rewards.push(SubgraphReward {
                    amount: raw_reward.amount.clone(),
                    claimed: raw_reward.claimed.clone(),
                    recovered: raw_reward.recovered.clone(),
                    remaining: raw_reward.amount - raw_reward.claimed - raw_reward.recovered,
                    address: raw_reward.token.id,
                    symbol: raw_reward.token.symbol,
                    name: raw_reward.token.name,
                    decimals: raw_reward.token.decimals.clone().to_u32().ok_or(
                        FetchSortedPaginatedCampaignsError::ConvertDecimals(
                            raw_reward.token.decimals,
                        ),
                    )?,
                });
            }

            campaigns.push(SubgraphCampaign {
                id: raw_campaign.id,
                created_at: raw_campaign
                    .creation_timestamp
                    .try_into()
                    .map_err(FetchSortedPaginatedCampaignsError::ConvertTimestamp)?,
                owner: raw_campaign.owner,
                pending_owner: raw_campaign.pending_owner,
                from: raw_campaign
                    .from
                    .try_into()
                    .map_err(FetchSortedPaginatedCampaignsError::ConvertTimestamp)?,
                to: raw_campaign
                    .to
                    .try_into()
                    .map_err(FetchSortedPaginatedCampaignsError::ConvertTimestamp)?,
                pool: raw_campaign.pool,
                specification: raw_campaign.specification,
                root: raw_campaign.root,
                data: raw_campaign.data,
                rewards,
            })
        }

        Ok((campaigns_amount, campaigns))
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_campaigns_claimed_rewards(
        &self,
        campaign_ids: HashSet<Bytes32>,
        account: Address,
    ) -> Result<HashMap<Bytes32, HashMap<Address, BigUint>>, SubgraphQueryError> {
        if campaign_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let response = self
            .0
            .query(ClaimedRewardsByCampaignAndAccountQuery::build(
                ClaimedRewardsByCampaignAndAccountVariables {
                    campaign_ids: Some(campaign_ids.into_iter().collect::<Vec<Bytes32>>()),
                    account: Some(account),
                },
            ))
            .await?;

        let mut out = HashMap::<Bytes32, HashMap<Address, BigUint>>::new();
        for campaign in response.campaigns.into_iter() {
            for reward in campaign.rewards.into_iter() {
                for claimed_by_account in reward.claimed_by_account.into_iter() {
                    let claimed_reward_amount = out
                        .entry(campaign.id)
                        .or_default()
                        .entry(reward.token.id)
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
        let response = self
            .0
            .query(WhitelistedRewardTokenQuery::build(()))
            .await
            .map_err(FetchWhitelistedRewardTokensError::Query)?
            .whitelisted_reward_tokens;

        let mut whitelisted_reward_tokens = vec![];
        for data in response.into_iter() {
            whitelisted_reward_tokens.push(SubgraphWhitelistedRewardToken {
                token: Token {
                    address: data.token.id,
                    symbol: data.token.symbol,
                    name: data.token.name,
                    decimals: data.token.decimals.clone().to_u32().ok_or(
                        FetchWhitelistedRewardTokensError::ConvertDecimals(data.token.decimals),
                    )?,
                },
                minimum_rate: data.minimum_rate,
            });
        }

        Ok(whitelisted_reward_tokens)
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_erc20_tokens(
        &self,
        addresses: HashSet<Address>,
    ) -> Result<HashMap<Address, Token>, FetchErc20TokensError> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        let response = self
            .0
            .query(Erc20TokensQuery::build(Erc20TokensVariables {
                addresses: Some(addresses.into_iter().collect()),
            }))
            .await
            .map_err(FetchErc20TokensError::Query)?;

        let mut out = HashMap::new();
        for token in response.tokens.into_iter() {
            out.insert(
                token.id,
                Token {
                    address: token.id,
                    decimals: token
                        .decimals
                        .clone()
                        .to_u32()
                        .ok_or(FetchErc20TokensError::ConvertDecimals(token.decimals))?,
                    name: token.name,
                    symbol: token.symbol,
                },
            );
        }

        Ok(out)
    }
}
