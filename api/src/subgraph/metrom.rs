use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    types::{Address, BigUint, Bytes, Bytes32, NaiveDateTimeFromBigUintError},
};
use thiserror::Error;

use super::{metrom_subgraph_schema::{self as schema}, SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

// whitelisted reward tokens query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: Address,
}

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

pub struct SubgraphWhitelistedRewardToken {
    pub token_address: Address,
    pub minimum_rate: BigUint,
}

// activity query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Transaction")]
struct SubgraphTransaction {
    id: Bytes32,
    timestamp: BigUint,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Token")]
pub struct SubgraphTokenId {
    pub id: Address,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "ClaimRewardEvent")]
struct SubgraphClaimRewardEvent {
    id: Bytes,
    transaction: SubgraphTransaction,
    token: SubgraphTokenId,
    amount: BigUint,
    receiver: Address,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Campaign")]
struct SubgraphCampaign {
    id: Bytes32,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "CreateCampaignEvent")]
struct SubgraphCreateCampaignEvent {
    id: Bytes,
    transaction: SubgraphTransaction,
    campaign: SubgraphCampaign,
}

#[derive(QueryVariables, Debug)]
pub struct ActivitiesVariables {
    address: Option<Address>,
    from: Option<BigUint>,
    to: Option<BigUint>,
    last_id: Option<Bytes>,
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

pub struct Transaction {
    pub hash: Bytes32,
    pub timestamp: NaiveDateTime,
}

pub struct ClaimReward {
    pub token_address: Address,
    pub amount: BigUint,
    pub receiver: Address,
}

pub enum ActivitiesPayload {
    ClaimReward(ClaimReward),
    CreateCampaign(Bytes32),
}

pub struct Activities {
    pub id: Bytes,
    pub transaction: Transaction,
    pub payload: ActivitiesPayload,
}

// campaigns owned by address

#[derive(QueryVariables, Debug)]
pub struct CampaignIdsByOwnerVariables {
    owner: Option<Address>,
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
    ConvertTimestamp(#[source] NaiveDateTimeFromBigUintError),
}

#[derive(Error, Debug)]
pub enum FetchCampaignIdsByOwnerError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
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
                token_address: data.token.id,
                minimum_rate: data.minimum_rate,
            });
        }

        Ok(whitelisted_reward_tokens)
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_activities(
        &self,
        address: Address,
        from: BigUint,
        to: BigUint,
    ) -> Result<Vec<Activities>, FetchActivitiesError> {
        let mut last_id = Bytes::empty();
        let mut activities = vec![];

        loop {
            let claim_reward_events = self
                .0
                .query(ClaimRewardActivitiesQuery::build(ActivitiesVariables {
                    address: Some(address),
                    from: Some(from.clone()),
                    to: Some(to.clone()),
                    last_id: Some(last_id),
                }))
                .await
                .map_err(FetchActivitiesError::Query)?.claim_reward_events;

            last_id = if claim_reward_events.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::empty()
            } else {
                claim_reward_events.last().unwrap().id.clone()
            };

            for claim_reward_event in claim_reward_events.into_iter() {
                let timestamp: NaiveDateTime = claim_reward_event
                    .transaction
                    .timestamp
                    .try_into()
                    .map_err(FetchActivitiesError::ConvertTimestamp)?;

                let transaction = Transaction {
                    hash: claim_reward_event.transaction.id,
                    timestamp,
                };

                activities.push(Activities {
                    id: claim_reward_event.id,
                    transaction,
                    payload: ActivitiesPayload::ClaimReward(ClaimReward {
                        token_address: claim_reward_event.token.id,
                        amount: claim_reward_event.amount,
                        receiver: claim_reward_event.receiver,
                    }),
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        let mut last_id = Bytes::empty();
        
        loop {
            let create_campaign_events = self
                .0
                .query(CreateCampaignActivitiesQuery::build(ActivitiesVariables {
                    address: Some(address),
                    from: Some(from.clone()),
                    to: Some(to.clone()),
                    last_id: Some(last_id),
                }))
                .await
                .map_err(FetchActivitiesError::Query)?.create_campaign_events;

            last_id = if create_campaign_events.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::empty()
            } else {
                create_campaign_events.last().unwrap().id.clone()
            };

            for create_campaign_event in create_campaign_events.into_iter() {
                let timestamp: NaiveDateTime = create_campaign_event
                    .transaction
                    .timestamp
                    .try_into()
                    .map_err(FetchActivitiesError::ConvertTimestamp)?;
    
                let transaction = Transaction {
                    hash: create_campaign_event.transaction.id,
                    timestamp,
                };
    
                activities.push(Activities {
                    id: create_campaign_event.id,
                    transaction,
                    payload: ActivitiesPayload::CreateCampaign(create_campaign_event.campaign.id),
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
    ) -> Result<Vec<Bytes32>, FetchCampaignIdsByOwnerError> {
        let response = self
            .0
            .query(CampaignIdsByOwnerQuery::build(
                CampaignIdsByOwnerVariables {
                    owner: Some(address),
                },
            ))
            .await
            .map_err(FetchCampaignIdsByOwnerError::Query)?;

        Ok(response
            .campaigns
            .into_iter()
            .map(|campaign| campaign.id)
            .collect())
    }
}
