use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    traits::ToPrimitive,
    types::{Address, BigUint, Bytes, Bytes32, NaiveDateTimeFromBigUintError},
};
use thiserror::Error;

use crate::utils::{humanize_token_amount, HumanizeTokenAmountError};

use super::{metrom_subgraph_schema as schema, SUBGRAPH_MAX_RPS, SUBGRAPH_TIMEOUT};

// whitelisted reward tokens query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Token")]
pub struct SubgraphToken {
    pub id: Address,
    pub decimals: BigUint,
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
    pub minimum_rate: f64,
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
pub struct ActivityVariables {
    address: Option<Address>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "Query",
    variables = "ActivityVariables"
)]
struct ActivityQuery {
    #[arguments(first: 50, where: { transaction_: { from: $address } })]
    claim_reward_events: Vec<SubgraphClaimRewardEvent>,
    #[arguments(first: 50, where: { transaction_: { from: $address } })]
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

pub enum ActivityPayload {
    ClaimReward(ClaimReward),
    CreateCampaign(Bytes32),
}

pub struct Activity {
    pub id: Bytes,
    pub transaction: Transaction,
    pub payload: ActivityPayload,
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
    #[error("An error occurred when converting decimals {0} to u32")]
    ConvertDecimals(BigUint),
    #[error("An error occurred when humanizing a whitelisted reward token rate")]
    HumanizeRate(#[source] HumanizeTokenAmountError),
}

#[derive(Error, Debug)]
pub enum FetchActivityError {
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
            let decimals = data.token.decimals.clone().to_u32().ok_or(
                FetchWhitelistedRewardTokensError::ConvertDecimals(data.token.decimals),
            )?;

            let minimum_rate = humanize_token_amount(data.minimum_rate, decimals)
                .map_err(FetchWhitelistedRewardTokensError::HumanizeRate)?;

            whitelisted_reward_tokens.push(SubgraphWhitelistedRewardToken {
                token_address: data.token.id,
                minimum_rate,
            });
        }

        Ok(whitelisted_reward_tokens)
    }

    #[tracing::instrument(skip_all)]
    pub async fn fetch_activity(
        &self,
        address: Address,
    ) -> Result<Vec<Activity>, FetchActivityError> {
        let response = self
            .0
            .query(ActivityQuery::build(ActivityVariables {
                address: Some(address),
            }))
            .await
            .map_err(FetchActivityError::Query)?;

        let mut activities = vec![];

        for claim_reward_event in response.claim_reward_events.into_iter() {
            let timestamp: NaiveDateTime = claim_reward_event
                .transaction
                .timestamp
                .try_into()
                .map_err(FetchActivityError::ConvertTimestamp)?;

            let transaction = Transaction {
                hash: claim_reward_event.transaction.id,
                timestamp,
            };

            activities.push(Activity {
                id: claim_reward_event.id,
                transaction,
                payload: ActivityPayload::ClaimReward(ClaimReward {
                    token_address: claim_reward_event.token.id,
                    amount: claim_reward_event.amount,
                    receiver: claim_reward_event.receiver,
                }),
            });
        }

        for create_campaign_event in response.create_campaign_events.into_iter() {
            let timestamp: NaiveDateTime = create_campaign_event
                .transaction
                .timestamp
                .try_into()
                .map_err(FetchActivityError::ConvertTimestamp)?;

            let transaction = Transaction {
                hash: create_campaign_event.transaction.id,
                timestamp,
            };

            activities.push(Activity {
                id: create_campaign_event.id,
                transaction,
                payload: ActivityPayload::CreateCampaign(create_campaign_event.campaign.id),
            });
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
