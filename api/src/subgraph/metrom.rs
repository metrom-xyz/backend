use alloy::primitives::{Address, Bytes, B256, U256};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{metrom_subgraph_schema as schema, SerdeAddress, SerdeB256, SerdeBytes, SerdeU256},
    utils::{naive_date_time_to_u256, u256_to_naive_date_time, NaiveDateTimeFromU256Error},
};
use thiserror::Error;

use super::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

// whitelisted reward tokens query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "WhitelistedRewardToken")]
struct WhitelistedRewardToken {
    token: SubgraphToken,
    minimum_rate: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Query")]
struct WhitelistedRewardTokensQuery {
    whitelisted_reward_tokens: Vec<WhitelistedRewardToken>,
}

// whitelisted fee tokens query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "WhitelistedFeeToken")]
struct WhitelistedFeeToken {
    token: SubgraphToken,
    minimum_rate: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Query")]
struct WhitelistedFeeTokensQuery {
    whitelisted_fee_tokens: Vec<WhitelistedFeeToken>,
}

pub struct SubgraphWhitelistedToken {
    pub token_address: Address,
    pub minimum_rate: U256,
}

// activity query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Transaction")]
struct SubgraphTransaction {
    id: SerdeB256,
    timestamp: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Token")]
pub struct SubgraphTokenId {
    pub id: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "ClaimRewardEvent")]
struct SubgraphClaimRewardEvent {
    id: SerdeBytes,
    transaction: SubgraphTransaction,
    token: SubgraphTokenId,
    amount: SerdeU256,
    receiver: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "RewardsCampaign")]
struct SubgraphRewardsCampaign {
    id: SerdeB256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "PointsCampaign")]
struct SubgraphPointsCampaign {
    id: SerdeB256,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "CreateRewardsCampaignEvent"
)]
struct SubgraphCreateRewardsCampaignEvent {
    id: SerdeBytes,
    transaction: SubgraphTransaction,
    campaign: SubgraphRewardsCampaign,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "CreatePointsCampaignEvent")]
struct SubgraphCreatePointsCampaignEvent {
    id: SerdeBytes,
    transaction: SubgraphTransaction,
    campaign: SubgraphPointsCampaign,
}

#[derive(QueryVariables, Debug)]
pub struct ActivitiesVariables {
    address: Option<SerdeAddress>,
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_create_rewards_campaign_events_id: Option<SerdeBytes>,
    last_create_points_campaign_events_id: Option<SerdeBytes>,
    last_claim_events_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "Query",
    variables = "ActivitiesVariables"
)]
struct ActivitiesQuery {
    #[arguments(
        first: $page_size,
        orderBy: id,
        orderDirection: asc,
        where: {
            id_gt: $last_create_rewards_campaign_events_id,
            transaction_: {
                from: $address,
                timestamp_gte: $from,
                timestamp_lt: $to
            }
        }
    )]
    create_rewards_campaign_events: Vec<SubgraphCreateRewardsCampaignEvent>,
    #[arguments(
        first: $page_size,
        orderBy: id,
        orderDirection: asc,
        where: {
            id_gt: $last_create_points_campaign_events_id,
            transaction_: {
                from: $address,
                timestamp_gte: $from,
                timestamp_lt: $to
            }
        }
    )]
    create_points_campaign_events: Vec<SubgraphCreatePointsCampaignEvent>,
    #[arguments(
        first: $page_size,
        orderBy: id,
        orderDirection: asc,
        where: {
            id_gt: $last_claim_events_id,
            transaction_: {
                from: $address,
                timestamp_gte: $from,
                timestamp_lt: $to
            }
        }
    )]
    claim_reward_events: Vec<SubgraphClaimRewardEvent>,
}

// campaigns owned by address query structs

#[derive(QueryVariables, Debug)]
pub struct CampaignIdsByOwnerVariables {
    page_size: i32,
    owner: Option<SerdeAddress>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "Query",
    variables = "CampaignIdsByOwnerVariables"
)]
struct CampaignIdsByOwnerQuery {
    #[arguments(first: $page_size, where: { owner: $owner })]
    rewards_campaigns: Vec<SubgraphRewardsCampaign>,
    #[arguments(first: $page_size, where: { owner: $owner })]
    points_campaigns: Vec<SubgraphPointsCampaign>,
}

#[derive(Debug)]
pub struct Transaction {
    pub hash: B256,
    pub timestamp: NaiveDateTime,
}

#[derive(Debug)]
pub struct ClaimReward {
    pub token_address: Address,
    pub amount: U256,
    pub receiver: Address,
}

#[derive(Debug)]
pub enum ActivitiesPayload {
    ClaimReward(ClaimReward),
    CreateCampaign(B256),
}

#[derive(Debug)]
pub struct Activity {
    pub id: Bytes,
    pub transaction: Transaction,
    pub payload: ActivitiesPayload,
}

#[derive(Error, Debug)]
pub enum FetchActivitiesError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("An error occurred when converting timestamp to NaiveDateTime")]
    ConvertTimestamp(#[source] NaiveDateTimeFromU256Error),
}

#[derive(Error, Debug)]
pub enum FetchCampaignIdsByOwnerError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
}

pub struct MetromSubgraphClient {
    pub chain_id: i32,
    client: SubgraphClient,
}

impl MetromSubgraphClient {
    pub fn new<U: reqwest::IntoUrl>(chain_id: i32, url: U) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            chain_id,
            client: SubgraphClient::new(url, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)?,
        })
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_whitelisted_reward_tokens(
        &self,
    ) -> Result<Vec<SubgraphWhitelistedToken>, SubgraphQueryError> {
        let response = self
            .client
            .query(WhitelistedRewardTokensQuery::build(()))
            .await?
            .whitelisted_reward_tokens;

        let mut whitelisted_reward_tokens = vec![];
        for data in response.into_iter() {
            whitelisted_reward_tokens.push(SubgraphWhitelistedToken {
                token_address: data.token.id.0,
                minimum_rate: data.minimum_rate.0,
            });
        }

        Ok(whitelisted_reward_tokens)
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_whitelisted_fee_tokens(
        &self,
    ) -> Result<Vec<SubgraphWhitelistedToken>, SubgraphQueryError> {
        let response = self
            .client
            .query(WhitelistedFeeTokensQuery::build(()))
            .await?
            .whitelisted_fee_tokens;

        let mut whitelisted_fee_tokens = vec![];
        for data in response.into_iter() {
            whitelisted_fee_tokens.push(SubgraphWhitelistedToken {
                token_address: data.token.id.0,
                minimum_rate: data.minimum_rate.0,
            });
        }

        Ok(whitelisted_fee_tokens)
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_activities(
        &self,
        address: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> Result<Vec<Activity>, FetchActivitiesError> {
        let mut activities = vec![];
        let page_size = SUBGRAPH_PAGE_SIZE / 3;
        let mut last_create_rewards_campaign_events_id = Bytes::new();
        let mut last_create_points_campaign_events_id = Bytes::new();
        let mut last_claim_events_id = Bytes::new();

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        loop {
            let raw_activities = self
                .client
                .query(ActivitiesQuery::build(ActivitiesVariables {
                    address: Some(address.into()),
                    from,
                    to,
                    page_size,
                    last_create_rewards_campaign_events_id: Some(SerdeBytes(
                        last_create_rewards_campaign_events_id.clone(),
                    )),
                    last_create_points_campaign_events_id: Some(SerdeBytes(
                        last_create_points_campaign_events_id.clone(),
                    )),
                    last_claim_events_id: Some(SerdeBytes(last_claim_events_id.clone())),
                }))
                .await
                .map_err(FetchActivitiesError::Query)?;

            if let Some(last) = raw_activities.create_rewards_campaign_events.last() {
                last_create_rewards_campaign_events_id = last.id.0.clone();
            }
            if let Some(last) = raw_activities.create_points_campaign_events.last() {
                last_create_points_campaign_events_id = last.id.0.clone();
            }
            if let Some(last) = raw_activities.claim_reward_events.last() {
                last_claim_events_id = last.id.0.clone();
            }

            let should_break = raw_activities.create_rewards_campaign_events.len()
                < page_size as usize
                && raw_activities.create_points_campaign_events.len() < page_size as usize
                && raw_activities.claim_reward_events.len() < page_size as usize;

            for event in raw_activities.claim_reward_events.into_iter() {
                let timestamp: NaiveDateTime =
                    u256_to_naive_date_time(event.transaction.timestamp.0)
                        .map_err(FetchActivitiesError::ConvertTimestamp)?;

                let transaction = Transaction {
                    hash: event.transaction.id.0,
                    timestamp,
                };

                activities.push(Activity {
                    id: event.id.0,
                    transaction,
                    payload: ActivitiesPayload::ClaimReward(ClaimReward {
                        token_address: event.token.id.0,
                        amount: event.amount.0,
                        receiver: event.receiver.0,
                    }),
                });
            }

            for event in raw_activities.create_rewards_campaign_events.into_iter() {
                let timestamp: NaiveDateTime =
                    u256_to_naive_date_time(event.transaction.timestamp.0)
                        .map_err(FetchActivitiesError::ConvertTimestamp)?;

                let transaction = Transaction {
                    hash: event.transaction.id.0,
                    timestamp,
                };

                activities.push(Activity {
                    id: event.id.0,
                    transaction,
                    payload: ActivitiesPayload::CreateCampaign(event.campaign.id.0),
                });
            }

            for event in raw_activities.create_points_campaign_events.into_iter() {
                let timestamp: NaiveDateTime =
                    u256_to_naive_date_time(event.transaction.timestamp.0)
                        .map_err(FetchActivitiesError::ConvertTimestamp)?;

                let transaction = Transaction {
                    hash: event.transaction.id.0,
                    timestamp,
                };

                activities.push(Activity {
                    id: event.id.0,
                    transaction,
                    payload: ActivitiesPayload::CreateCampaign(event.campaign.id.0),
                });
            }

            if should_break {
                break;
            }
        }

        Ok(activities)
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_campaign_ids_by_owner(
        &self,
        address: Address,
    ) -> Result<(i32, Vec<B256>), FetchCampaignIdsByOwnerError> {
        let response = self
            .client
            .query(CampaignIdsByOwnerQuery::build(
                CampaignIdsByOwnerVariables {
                    page_size: SUBGRAPH_PAGE_SIZE / 2,
                    owner: Some(address.into()),
                },
            ))
            .await
            .map_err(FetchCampaignIdsByOwnerError::Query)?;

        let mut ids = vec![];

        for campaign in response.rewards_campaigns.into_iter() {
            ids.push(campaign.id.0);
        }

        for campaign in response.points_campaigns.into_iter() {
            ids.push(campaign.id.0);
        }

        Ok((self.chain_id, ids))
    }
}
