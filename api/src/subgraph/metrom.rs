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
struct WhitelistedRewardTokenQuery {
    whitelisted_reward_tokens: Vec<WhitelistedRewardToken>,
}

pub struct SubgraphWhitelistedRewardToken {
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
#[cynic(schema = "metrom-subgraph", graphql_type = "Campaign")]
struct SubgraphCampaign {
    id: SerdeB256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "CreateCampaignEvent")]
struct SubgraphCreateCampaignEvent {
    id: SerdeBytes,
    transaction: SubgraphTransaction,
    campaign: SubgraphCampaign,
}

#[derive(QueryVariables, Debug)]
pub struct ActivitiesVariables {
    address: Option<SerdeAddress>,
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "Query",
    variables = "ActivitiesVariables"
)]
struct ClaimRewardActivitiesQuery {
    #[arguments(where: {
        id_gt: $last_id,
        transaction_: {
            from: $address,
            timestamp_gte: $from,
            timestamp_lt: $to
        }
    })]
    claim_reward_events: Vec<SubgraphClaimRewardEvent>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "Query",
    variables = "ActivitiesVariables"
)]
struct CreateCampaignActivitiesQuery {
    #[arguments(where: {
        id_gt: $last_id,
        transaction_: {
            from: $address,
            timestamp_gte: $from,
            timestamp_lt: $to
        }
    })]
    create_campaign_events: Vec<SubgraphCreateCampaignEvent>,
}

// campaigns owned by address query structs

#[derive(QueryVariables, Debug)]
pub struct CampaignIdsByOwnerVariables {
    owner: Option<SerdeAddress>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "Query",
    variables = "CampaignIdsByOwnerVariables"
)]
struct CampaignIdsByOwnerQuery {
    #[arguments(first: 1000, where: { owner: $owner })]
    campaigns: Vec<SubgraphCampaign>,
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
pub enum FetchWhitelistedRewardTokensError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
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
    ) -> Result<Vec<SubgraphWhitelistedRewardToken>, FetchWhitelistedRewardTokensError> {
        let response = self
            .client
            .query(WhitelistedRewardTokenQuery::build(()))
            .await
            .map_err(FetchWhitelistedRewardTokensError::Query)?
            .whitelisted_reward_tokens;

        let mut whitelisted_reward_tokens = vec![];
        for data in response.into_iter() {
            whitelisted_reward_tokens.push(SubgraphWhitelistedRewardToken {
                token_address: data.token.id.0,
                minimum_rate: data.minimum_rate.0,
            });
        }

        Ok(whitelisted_reward_tokens)
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_activities(
        &self,
        address: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> Result<Vec<Activity>, FetchActivitiesError> {
        let mut last_id = Bytes::new();
        let mut activities = vec![];

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        loop {
            let claim_reward_events = self
                .client
                .query(ClaimRewardActivitiesQuery::build(ActivitiesVariables {
                    address: Some(address.into()),
                    from,
                    to,
                    last_id: Some(last_id.into()),
                }))
                .await
                .map_err(FetchActivitiesError::Query)?
                .claim_reward_events;

            last_id = if claim_reward_events.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                claim_reward_events.last().unwrap().id.0.clone()
            };

            for claim_reward_event in claim_reward_events.into_iter() {
                let timestamp: NaiveDateTime =
                    u256_to_naive_date_time(claim_reward_event.transaction.timestamp.0)
                        .map_err(FetchActivitiesError::ConvertTimestamp)?;

                let transaction = Transaction {
                    hash: claim_reward_event.transaction.id.0,
                    timestamp,
                };

                activities.push(Activity {
                    id: claim_reward_event.id.0,
                    transaction,
                    payload: ActivitiesPayload::ClaimReward(ClaimReward {
                        token_address: claim_reward_event.token.id.0,
                        amount: claim_reward_event.amount.0,
                        receiver: claim_reward_event.receiver.0,
                    }),
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        let mut last_id = Bytes::new();

        loop {
            let create_campaign_events = self
                .client
                .query(CreateCampaignActivitiesQuery::build(ActivitiesVariables {
                    address: Some(address.into()),
                    from,
                    to,
                    last_id: Some(last_id.into()),
                }))
                .await
                .map_err(FetchActivitiesError::Query)?
                .create_campaign_events;

            last_id = if create_campaign_events.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                create_campaign_events.last().unwrap().id.0.clone()
            };

            for create_campaign_event in create_campaign_events.into_iter() {
                let timestamp: NaiveDateTime =
                    u256_to_naive_date_time(create_campaign_event.transaction.timestamp.0)
                        .map_err(FetchActivitiesError::ConvertTimestamp)?;

                let transaction = Transaction {
                    hash: create_campaign_event.transaction.id.0,
                    timestamp,
                };

                activities.push(Activity {
                    id: create_campaign_event.id.0,
                    transaction,
                    payload: ActivitiesPayload::CreateCampaign(create_campaign_event.campaign.id.0),
                });
            }

            if last_id.is_empty() {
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
                    owner: Some(address.into()),
                },
            ))
            .await
            .map_err(FetchCampaignIdsByOwnerError::Query)?;

        Ok((
            self.chain_id,
            response
                .campaigns
                .into_iter()
                .map(|campaign| campaign.id.0)
                .collect(),
        ))
    }
}
