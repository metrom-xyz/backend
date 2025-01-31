use alloy::primitives::{ruint::FromUintError, Address, Bytes, B256, U256};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{metrom_subgraph_schema as schema, SerdeAddress, SerdeB256, SerdeBytes, SerdeU256},
    types::LightBlock,
    utils::{u256_to_naive_date_time, NaiveDateTimeFromU256Error},
};
use thiserror::Error;

use crate::constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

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

impl IndexedSubgraphCampaign {
    pub fn points(&self) -> Option<U256> {
        if let IndexedSubgraphCampaignDistributables::Points(points) = self.distributables {
            Some(points)
        } else {
            None
        }
    }

    pub fn rewards(&self) -> Vec<IndexedSubgraphReward> {
        if let IndexedSubgraphCampaignDistributables::Rewards(rewards) = &self.distributables {
            rewards.clone()
        } else {
            vec![]
        }
    }
}

#[derive(Error, Debug)]
pub enum FetchMetromDeploymentBlockError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("Expected 1 Metrom to be returned, but 0 were received")]
    InconsistentMetromsAmount,
    #[error("Error while converting block number to i64")]
    ConvertBlocknumber(FromUintError<i64>),
    #[error("Error while converting block timestamp to i64")]
    ConvertTimestamp(NaiveDateTimeFromU256Error),
}

#[derive(Error, Debug)]
pub enum FetchNewCampaignsInRangeError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("No rewards for campaign")]
    NoRewards,
    #[error("Error while converting block number to i64")]
    ConvertBlocknumber(#[source] FromUintError<i64>),
    #[error("Error while converting timestamp to i64")]
    ConvertTimestamp(#[source] NaiveDateTimeFromU256Error),
    #[error("Error while converting kind to u32")]
    ConvertKind(#[source] FromUintError<u32>),
}

pub struct MetromSubgraphClient(SubgraphClient);

#[cfg_attr(test, mockall::automock)]
impl MetromSubgraphClient {
    pub fn new<U: reqwest::IntoUrl + 'static>(url: U) -> Result<Self, SubgraphClientError> {
        Ok(Self(SubgraphClient::new(
            url,
            SUBGRAPH_TIMEOUT,
            SUBGRAPH_MAX_RPS,
        )?))
    }

    pub async fn fetch_metrom_deployment_block(
        &self,
    ) -> Result<LightBlock, FetchMetromDeploymentBlockError> {
        let deployment_tx = self
            .0
            .query(MetromDeploymentTxQuery::build(()))
            .await
            .map_err(FetchMetromDeploymentBlockError::Query)?
            .metroms
            .pop()
            .ok_or(FetchMetromDeploymentBlockError::InconsistentMetromsAmount)?
            .transaction;

        let number: i64 = deployment_tx
            .block_number
            .0
            .try_into()
            .map_err(FetchMetromDeploymentBlockError::ConvertBlocknumber)?;
        let timestamp = u256_to_naive_date_time(deployment_tx.timestamp.0)
            .map_err(FetchMetromDeploymentBlockError::ConvertTimestamp)?;

        Ok(LightBlock { number, timestamp })
    }

    pub async fn fetch_new_campaigns_in_blocks_range(
        &self,
        from_block: i64,
        to_block: i64,
    ) -> Result<Vec<IndexedSubgraphCampaign>, FetchNewCampaignsInRangeError> {
        let mut indexed_subgraph_campaigns = vec![];
        let page_size = SUBGRAPH_PAGE_SIZE / 2;
        let mut last_rewards_campaigns_id = B256::ZERO;
        let mut last_points_campaigns_id = B256::ZERO;

        loop {
            let new_campaigns = self
                .0
                .query(NewCampaignsInRangeQuery::build(
                    NewCampaignsInRangeVariables {
                        from_block: Some(SerdeU256(U256::from(from_block))),
                        to_block: Some(SerdeU256(U256::from(to_block))),
                        page_size: SUBGRAPH_PAGE_SIZE,
                        last_rewards_campaigns_id: Some(SerdeB256(last_rewards_campaigns_id)),
                        last_points_campaigns_id: Some(SerdeB256(last_points_campaigns_id)),
                    },
                ))
                .await
                .map_err(FetchNewCampaignsInRangeError::Query)?;

            if let Some(last) = new_campaigns.rewards_campaigns.last() {
                last_rewards_campaigns_id = last.id.0;
            }
            if let Some(last) = new_campaigns.points_campaigns.last() {
                last_points_campaigns_id = last.id.0;
            }

            let should_break = new_campaigns.rewards_campaigns.len() < page_size as usize
                && new_campaigns.points_campaigns.len() < page_size as usize;

            for new_campaign in new_campaigns.rewards_campaigns.into_iter() {
                if new_campaign.create_event.rewards.is_empty() {
                    Err(FetchNewCampaignsInRangeError::NoRewards)?;
                }

                indexed_subgraph_campaigns.push(IndexedSubgraphCampaign {
                    id: new_campaign.id.0,
                    created_at: u256_to_naive_date_time(
                        new_campaign.create_event.transaction.timestamp.0,
                    )
                    .map_err(FetchNewCampaignsInRangeError::ConvertTimestamp)?,
                    from: u256_to_naive_date_time(new_campaign.create_event.from.0)
                        .map_err(FetchNewCampaignsInRangeError::ConvertTimestamp)?,
                    to: u256_to_naive_date_time(new_campaign.create_event.to.0)
                        .map_err(FetchNewCampaignsInRangeError::ConvertTimestamp)?,
                    kind: new_campaign
                        .create_event
                        .kind
                        .0
                        .try_into()
                        .map_err(FetchNewCampaignsInRangeError::ConvertKind)?,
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
                    )
                    .map_err(FetchNewCampaignsInRangeError::ConvertTimestamp)?,
                    from: u256_to_naive_date_time(new_campaign.create_event.from.0)
                        .map_err(FetchNewCampaignsInRangeError::ConvertTimestamp)?,
                    to: u256_to_naive_date_time(new_campaign.create_event.to.0)
                        .map_err(FetchNewCampaignsInRangeError::ConvertTimestamp)?,
                    kind: new_campaign
                        .create_event
                        .kind
                        .0
                        .try_into()
                        .map_err(FetchNewCampaignsInRangeError::ConvertKind)?,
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
