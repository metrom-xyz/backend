use std::{collections::HashSet, time::Duration};

use alloy::{
    hex::ToHexExt,
    primitives::{Address, Bytes, B256, U256},
};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use tracing::Instrument;

use crate::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{metrom_subgraph_schema as schema, SerdeAddress, SerdeB256, SerdeBytes, SerdeU256},
    types::LightBlock,
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};

// metrom deployment tx query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Transaction")]
struct Transaction {
    block_number: SerdeU256,
    timestamp: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Metrom")]
struct Metrom {
    transaction: Transaction,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Query")]
struct MetromDeploymentTxQuery {
    #[arguments(first: 1)]
    metroms: Vec<Metrom>,
}

// new campaigns in range query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Token")]
struct NewCampaignRewardToken {
    id: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Transaction")]
struct NewCampaignCreateTransaction {
    timestamp: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "CreatedCampaignReward")]
struct NewCampaignReward {
    token: NewCampaignRewardToken,
    amount: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "CreateRewardsCampaignEvent"
)]
struct NewRewardsCampaignCreateEvent {
    transaction: NewCampaignCreateTransaction,
    from: SerdeU256,
    to: SerdeU256,
    kind: SerdeU256,
    data: SerdeBytes,
    specification_hash: SerdeB256,
    rewards: Vec<NewCampaignReward>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "RewardsCampaign")]
struct NewRewardsCampaign {
    id: SerdeB256,
    create_event: NewRewardsCampaignCreateEvent,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "CreatePointsCampaignEvent")]
struct NewPointsCampaignCreateEvent {
    transaction: NewCampaignCreateTransaction,
    from: SerdeU256,
    to: SerdeU256,
    kind: SerdeU256,
    data: SerdeBytes,
    specification_hash: SerdeB256,
    points: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "PointsCampaign")]
struct NewPointsCampaign {
    id: SerdeB256,
    create_event: NewPointsCampaignCreateEvent,
}

#[derive(QueryVariables, Debug)]
struct NewCampaignsInRangeVariables {
    from_block: Option<SerdeU256>,
    to_block: Option<SerdeU256>,
    page_size: i32,
    last_rewards_campaigns_id: Option<SerdeB256>,
    last_points_campaigns_id: Option<SerdeB256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "Query",
    variables = "NewCampaignsInRangeVariables"
)]
struct NewCampaignsInRangeQuery {
    #[arguments(
        first: $page_size,
        orderBy: id,
        orderDirection: asc,
        where: {
            id_gt: $last_rewards_campaigns_id,
            creationBlockNumber_gt: $from_block,
            creationBlockNumber_lte: $to_block
        }
    )]
    rewards_campaigns: Vec<NewRewardsCampaign>,
    #[arguments(
        first: $page_size,
        orderBy: id,
        orderDirection: asc,
        where: {
            id_gt: $last_points_campaigns_id,
            creationBlockNumber_gt: $from_block,
            creationBlockNumber_lte: $to_block
        }
    )]
    points_campaigns: Vec<NewPointsCampaign>,
}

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

#[derive(QueryVariables, Debug)]
struct WhitelistedRewardTokensVariables {
    minimum_rate_gt: Option<SerdeU256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "Query",
    variables = "WhitelistedRewardTokensVariables"
)]
struct WhitelistedRewardTokensQuery {
    #[arguments(where: { minimumRate_gt: $minimum_rate_gt })]
    whitelisted_reward_tokens: Vec<WhitelistedRewardToken>,
}

// whitelisted fee tokens query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "WhitelistedFeeToken")]
struct WhitelistedFeeToken {
    token: SubgraphToken,
    minimum_rate: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct WhitelistedFeeTokensVariables {
    minimum_rate_gt: Option<SerdeU256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Query", variables = WhitelistedFeeTokensVariables)]
struct WhitelistedFeeTokensQuery {
    #[arguments(where: { minimumRate_gt: $minimum_rate_gt })]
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

// data hashes query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Transaction")]
struct WrappedTransactionTimestamp {
    timestamp: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "DistributeRewardEvent")]
struct DistributeRewardEvent {
    id: SerdeBytes,
    transaction: WrappedTransactionTimestamp,
    data_hash: SerdeB256,
}

#[derive(QueryVariables, Debug)]
pub struct DataHashesVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeBytes>,
    campaign_id: Option<String>,
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "Query",
    variables = "DataHashesVariables"
)]
struct DataHashesQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_id,
            campaign: $campaign_id,
            transaction_: { timestamp_gt: $from, timestamp_lte: $to }
        }
    )]
    distribute_reward_events: Vec<DistributeRewardEvent>,
}

// claim accounts query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "ClaimedByAccount")]
struct ClaimedByAccount {
    id: SerdeBytes,
    account: SerdeAddress,
}

#[derive(QueryVariables, Debug)]
pub struct ClaimedByAccountsVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "metrom-subgraph",
    graphql_type = "Query",
    variables = "ClaimedByAccountsVariables"
)]
struct ClaimedByAccountsQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id })]
    claimed_by_accounts: Vec<ClaimedByAccount>,
}

#[derive(Clone, Debug)]
pub struct IndexedSubgraphReward {
    pub token: Address,
    pub amount: U256,
}

#[derive(Clone, Debug)]
pub enum IndexedSubgraphCampaignDistributables {
    Rewards(Vec<IndexedSubgraphReward>),
    Points(U256),
}

#[derive(Clone, Debug)]
pub struct IndexedSubgraphCampaign {
    pub id: B256,
    pub created_at: NaiveDateTime,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub kind: u32,
    pub data: Bytes,
    pub specification_hash: B256,
    pub distributables: IndexedSubgraphCampaignDistributables,
}

#[derive(Debug)]
pub struct ActivityTransaction {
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
    pub transaction: ActivityTransaction,
    pub payload: ActivitiesPayload,
}

#[derive(Debug)]
pub struct DataHash {
    pub timestamp: NaiveDateTime,
    pub data_hash: B256,
}

pub struct MetromSubgraphClient {
    client: SubgraphClient,
    page_size: usize,
}

#[mockall::automock]
impl MetromSubgraphClient {
    pub fn new(
        url: String,
        timeout: Duration,
        max_rps: u32,
        page_size: usize,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            client: SubgraphClient::new(url, timeout, max_rps)?,
            page_size,
        })
    }

    pub async fn fetch_metrom_deployment_block(&self) -> anyhow::Result<LightBlock> {
        let deployment_tx = self
            .client
            .query(MetromDeploymentTxQuery::build(()))
            .in_current_span()
            .await?
            .metroms
            .pop()
            .context("No deployment transaction fetched")?
            .transaction;

        let number: i64 = deployment_tx.block_number.0.try_into()?;
        let timestamp = u256_to_naive_date_time(deployment_tx.timestamp.0)?;

        Ok(LightBlock { number, timestamp })
    }

    pub async fn fetch_new_campaigns_in_blocks_range(
        &self,
        from_block: i64,
        to_block: i64,
    ) -> anyhow::Result<Vec<IndexedSubgraphCampaign>> {
        let mut indexed_subgraph_campaigns = vec![];
        let page_size = self.page_size / 2;
        let mut last_rewards_campaigns_id = B256::ZERO;
        let mut last_points_campaigns_id = B256::ZERO;

        loop {
            let new_campaigns = self
                .client
                .query(NewCampaignsInRangeQuery::build(
                    NewCampaignsInRangeVariables {
                        from_block: Some(SerdeU256(U256::from(from_block))),
                        to_block: Some(SerdeU256(U256::from(to_block))),
                        page_size: self.page_size as i32,
                        last_rewards_campaigns_id: Some(SerdeB256(last_rewards_campaigns_id)),
                        last_points_campaigns_id: Some(SerdeB256(last_points_campaigns_id)),
                    },
                ))
                .in_current_span()
                .await?;

            println!(
                "SUBGRAPH RESPONSE WHILE FETCHING NEW REWARD CAMPAIGNS FROM BLOCK {} to {}: {:?}",
                from_block, to_block, new_campaigns
            );

            if let Some(last) = new_campaigns.rewards_campaigns.last() {
                last_rewards_campaigns_id = last.id.0;
            }
            if let Some(last) = new_campaigns.points_campaigns.last() {
                last_points_campaigns_id = last.id.0;
            }

            let should_break = new_campaigns.rewards_campaigns.len() < page_size
                && new_campaigns.points_campaigns.len() < page_size;

            for new_campaign in new_campaigns.rewards_campaigns.into_iter() {
                if new_campaign.create_event.rewards.is_empty() {
                    Err(anyhow::anyhow!("No rewards fetched for campaign"))?;
                }

                indexed_subgraph_campaigns.push(IndexedSubgraphCampaign {
                    id: new_campaign.id.0,
                    created_at: u256_to_naive_date_time(
                        new_campaign.create_event.transaction.timestamp.0,
                    )?,
                    from: u256_to_naive_date_time(new_campaign.create_event.from.0)?,
                    to: u256_to_naive_date_time(new_campaign.create_event.to.0)?,
                    kind: new_campaign.create_event.kind.0.try_into()?,
                    data: new_campaign.create_event.data.0,
                    specification_hash: new_campaign.create_event.specification_hash.0,
                    distributables: IndexedSubgraphCampaignDistributables::Rewards(
                        new_campaign
                            .create_event
                            .rewards
                            .into_iter()
                            .map(|reward| IndexedSubgraphReward {
                                token: reward.token.id.0,
                                amount: reward.amount.0,
                            })
                            .collect(),
                    ),
                });
            }

            for new_campaign in new_campaigns.points_campaigns.into_iter() {
                indexed_subgraph_campaigns.push(IndexedSubgraphCampaign {
                    id: new_campaign.id.0,
                    created_at: u256_to_naive_date_time(
                        new_campaign.create_event.transaction.timestamp.0,
                    )?,
                    from: u256_to_naive_date_time(new_campaign.create_event.from.0)?,
                    to: u256_to_naive_date_time(new_campaign.create_event.to.0)?,
                    kind: new_campaign.create_event.kind.0.try_into()?,
                    data: new_campaign.create_event.data.0,
                    specification_hash: new_campaign.create_event.specification_hash.0,
                    distributables: IndexedSubgraphCampaignDistributables::Points(
                        new_campaign.create_event.points.0,
                    ),
                });
            }

            if should_break {
                break;
            }
        }

        Ok(indexed_subgraph_campaigns)
    }

    pub async fn fetch_whitelisted_reward_tokens(
        &self,
    ) -> anyhow::Result<Vec<SubgraphWhitelistedToken>> {
        let response = self
            .client
            .query(WhitelistedRewardTokensQuery::build(
                WhitelistedRewardTokensVariables {
                    minimum_rate_gt: Some(U256::ZERO.into()),
                },
            ))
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

    pub async fn fetch_whitelisted_fee_tokens(
        &self,
    ) -> anyhow::Result<Vec<SubgraphWhitelistedToken>> {
        let response = self
            .client
            .query(WhitelistedFeeTokensQuery::build(
                WhitelistedFeeTokensVariables {
                    minimum_rate_gt: Some(U256::ZERO.into()),
                },
            ))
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

    pub async fn fetch_activities(
        &self,
        address: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Activity>> {
        let mut activities = vec![];
        let page_size = (self.page_size / 3).max(1);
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
                    page_size: page_size as i32,
                    last_create_rewards_campaign_events_id: Some(SerdeBytes(
                        last_create_rewards_campaign_events_id.clone(),
                    )),
                    last_create_points_campaign_events_id: Some(SerdeBytes(
                        last_create_points_campaign_events_id.clone(),
                    )),
                    last_claim_events_id: Some(SerdeBytes(last_claim_events_id.clone())),
                }))
                .await?;

            if let Some(last) = raw_activities.create_rewards_campaign_events.last() {
                last_create_rewards_campaign_events_id = last.id.0.clone();
            }
            if let Some(last) = raw_activities.create_points_campaign_events.last() {
                last_create_points_campaign_events_id = last.id.0.clone();
            }
            if let Some(last) = raw_activities.claim_reward_events.last() {
                last_claim_events_id = last.id.0.clone();
            }

            let should_break = raw_activities.create_rewards_campaign_events.len() < page_size
                && raw_activities.create_points_campaign_events.len() < page_size
                && raw_activities.claim_reward_events.len() < page_size;

            for event in raw_activities.claim_reward_events.into_iter() {
                let timestamp: NaiveDateTime =
                    u256_to_naive_date_time(event.transaction.timestamp.0)?;

                let transaction = ActivityTransaction {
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
                    u256_to_naive_date_time(event.transaction.timestamp.0)?;

                let transaction = ActivityTransaction {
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
                    u256_to_naive_date_time(event.transaction.timestamp.0)?;

                let transaction = ActivityTransaction {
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

    pub async fn fetch_campaign_ids_by_owner(&self, address: Address) -> anyhow::Result<Vec<B256>> {
        let response = self
            .client
            .query(CampaignIdsByOwnerQuery::build(
                CampaignIdsByOwnerVariables {
                    page_size: (self.page_size / 2) as i32,
                    owner: Some(address.into()),
                },
            ))
            .await?;

        let mut ids = vec![];

        for campaign in response.rewards_campaigns.into_iter() {
            ids.push(campaign.id.0);
        }

        for campaign in response.points_campaigns.into_iter() {
            ids.push(campaign.id.0);
        }

        Ok(ids)
    }

    pub async fn fetch_data_hashes_in_range(
        &self,
        campaign_id: B256,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<DataHash>> {
        let mut data_hashes = vec![];
        let mut last_id = Bytes::new();

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        loop {
            let raw_data_hashes = self
                .client
                .query(DataHashesQuery::build(DataHashesVariables {
                    page_size: Some(self.page_size as i32),
                    last_id: Some(last_id.into()),
                    campaign_id: Some(campaign_id.encode_hex_with_prefix()),
                    from,
                    to,
                }))
                .await?
                .distribute_reward_events;

            last_id = if raw_data_hashes.len() < self.page_size {
                Bytes::new()
            } else {
                raw_data_hashes.last().unwrap().id.0.clone()
            };

            for raw_data_hash in raw_data_hashes.into_iter() {
                data_hashes.push(DataHash {
                    timestamp: u256_to_naive_date_time(raw_data_hash.transaction.timestamp.0)?,
                    data_hash: raw_data_hash.data_hash.0,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(data_hashes)
    }

    pub async fn fetch_claim_accounts(&self) -> anyhow::Result<HashSet<Address>> {
        let mut accounts = HashSet::new();
        let mut last_id = Bytes::new();

        loop {
            let raw_claim_accounts = self
                .client
                .query(ClaimedByAccountsQuery::build(ClaimedByAccountsVariables {
                    page_size: Some(self.page_size as i32),
                    last_id: Some(last_id.into()),
                }))
                .await?
                .claimed_by_accounts;

            last_id = if raw_claim_accounts.len() < self.page_size {
                Bytes::new()
            } else {
                raw_claim_accounts.last().unwrap().id.0.clone()
            };

            for raw_claim_account in raw_claim_accounts.into_iter() {
                accounts.insert(raw_claim_account.account.0);
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(accounts)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_metrom_deployment_tx_query() {
        let operation = MetromDeploymentTxQuery::build(());
        assert_eq!(
            operation.query,
            "query MetromDeploymentTxQuery {\n  metroms(first: 1) {\n    transaction {\n      blockNumber\n      timestamp\n    }\n  }\n}\n"
        );
    }

    #[test]
    fn test_block_at_timestamp_query() {
        let operation = NewCampaignsInRangeQuery::build(NewCampaignsInRangeVariables {
            from_block: Some(SerdeU256(U256::from(100))),
            to_block: Some(SerdeU256(U256::from(200))),
            last_rewards_campaigns_id: Some(SerdeB256(
                "0x0000000000000000000000000000000000000000000000000000000000000000"
                    .parse::<B256>()
                    .unwrap(),
            )),
            last_points_campaigns_id: Some(SerdeB256(
                "0x0000000000000000000000000000000000000000000000000000000000000000"
                    .parse::<B256>()
                    .unwrap(),
            )),
            page_size: 10,
        });
        assert_eq!(
            operation.query,
            "query NewCampaignsInRangeQuery($fromBlock: BigInt, $toBlock: BigInt, $pageSize: Int!, $lastRewardsCampaignsId: Bytes, $lastPointsCampaignsId: Bytes) {\n  rewardsCampaigns(first: $pageSize, orderBy: id, orderDirection: asc, where: {id_gt: $lastRewardsCampaignsId, creationBlockNumber_gt: $fromBlock, creationBlockNumber_lte: $toBlock}) {\n    id\n    createEvent {\n      transaction {\n        timestamp\n      }\n      from\n      to\n      kind\n      data\n      specificationHash\n      rewards {\n        token {\n          id\n        }\n        amount\n      }\n    }\n  }\n  pointsCampaigns(first: $pageSize, orderBy: id, orderDirection: asc, where: {id_gt: $lastPointsCampaignsId, creationBlockNumber_gt: $fromBlock, creationBlockNumber_lte: $toBlock}) {\n    id\n    createEvent {\n      transaction {\n        timestamp\n      }\n      from\n      to\n      kind\n      data\n      specificationHash\n      points\n    }\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"fromBlock\":\"100\",\"toBlock\":\"200\",\"pageSize\":10,\"lastRewardsCampaignsId\":\"0x0000000000000000000000000000000000000000000000000000000000000000\",\"lastPointsCampaignsId\":\"0x0000000000000000000000000000000000000000000000000000000000000000\"}"
        );
    }
}
