use async_trait::async_trait;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    types::{Address, BigUint, Bytes32, NaiveDateTimeFromBigUintError},
};
#[cfg(test)]
use mockall::automock;
use thiserror::Error;

use super::{
    metrom_subgraph_schema as schema, SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT,
};
use crate::types::{IndexedSubgraphCampaign, IndexedSubgraphReward, LightBlock};

// metrom deployment tx query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Transaction")]
struct Transaction {
    block_number: BigUint,
    timestamp: BigUint,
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
    id: Address,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Transaction")]
struct NewCampaignCreateTransaction {
    timestamp: BigUint,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "CreatedCampaignReward")]
struct NewCampaignReward {
    token: NewCampaignRewardToken,
    amount: BigUint,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "CreateCampaignEvent")]
struct NewCampaignCreateEvent {
    transaction: NewCampaignCreateTransaction,
    from: BigUint,
    to: BigUint,
    pool: Address,
    specification: Bytes32,
    rewards: Vec<NewCampaignReward>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Campaign")]
struct NewCampaign {
    id: Bytes32,
    create_event: NewCampaignCreateEvent,
}

#[derive(QueryVariables, Debug)]
struct NewCampaignsInRangeVariables {
    from_block: Option<BigUint>,
    to_block: Option<BigUint>,
    page_size: i32,
    last_id: Option<Bytes32>,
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
            id_gt: $last_id,
            transaction_: { blockNumber_gt: $from_block, blockNumber_lte: $to_block }
        }
    )]
    campaigns: Vec<NewCampaign>,
}

#[derive(Error, Debug)]
pub enum FetchMetromDeploymentBlockError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("Expected 1 Metrom to be returned, but 0 were received")]
    InconsistentMetromsAmount,
    #[error("Error while converting block timestamp to date")]
    ConvertTimestamp(NaiveDateTimeFromBigUintError),
}

#[derive(Error, Debug)]
pub enum FetchNewCampaignsInRangeError {
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("No rewards for campaign")]
    NoRewards,
    #[error("Error while converting timestamp to date")]
    ConvertTimestamp(NaiveDateTimeFromBigUintError),
}

#[async_trait]
#[cfg_attr(test, automock)]
pub trait MetromSubgraph: Send + Sync + 'static {
    async fn fetch_metrom_deployment_block(
        &self,
    ) -> Result<LightBlock, FetchMetromDeploymentBlockError>;

    async fn fetch_new_campaigns_in_blocks_range(
        &self,
        from_block: &BigUint,
        to_block: &BigUint,
    ) -> Result<Vec<IndexedSubgraphCampaign>, FetchNewCampaignsInRangeError>;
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
}

#[async_trait]
impl MetromSubgraph for MetromSubgraphClient {
    #[tracing::instrument(skip_all)]
    async fn fetch_metrom_deployment_block(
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

        Ok(LightBlock {
            number: deployment_tx.block_number,
            timestamp: deployment_tx
                .timestamp
                .try_into()
                .map_err(FetchMetromDeploymentBlockError::ConvertTimestamp)?,
        })
    }

    #[tracing::instrument(skip_all, fields(from_block = %from_block, to_block = %to_block))]
    async fn fetch_new_campaigns_in_blocks_range(
        &self,
        from_block: &BigUint,
        to_block: &BigUint,
    ) -> Result<Vec<IndexedSubgraphCampaign>, FetchNewCampaignsInRangeError> {
        let mut indexed_subgraph_campaigns = vec![];
        let mut last_id = Bytes32::zero();

        loop {
            let new_campaigns = self
                .0
                .query(NewCampaignsInRangeQuery::build(
                    NewCampaignsInRangeVariables {
                        from_block: Some(from_block.clone()),
                        to_block: Some(to_block.clone()),
                        page_size: SUBGRAPH_PAGE_SIZE,
                        last_id: Some(last_id),
                    },
                ))
                .await
                .map_err(FetchNewCampaignsInRangeError::Query)?
                .campaigns;

            last_id = if new_campaigns.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes32::zero()
            } else {
                new_campaigns.last().unwrap().id
            };

            for new_campaign in new_campaigns.into_iter() {
                if new_campaign.create_event.rewards.is_empty() {
                    Err(FetchNewCampaignsInRangeError::NoRewards)?;
                }

                indexed_subgraph_campaigns.push(IndexedSubgraphCampaign {
                    id: new_campaign.id,
                    created_at: new_campaign
                        .create_event
                        .transaction
                        .timestamp
                        .try_into()
                        .map_err(FetchNewCampaignsInRangeError::ConvertTimestamp)?,
                    from: new_campaign
                        .create_event
                        .from
                        .try_into()
                        .map_err(FetchNewCampaignsInRangeError::ConvertTimestamp)?,
                    to: new_campaign
                        .create_event
                        .to
                        .try_into()
                        .map_err(FetchNewCampaignsInRangeError::ConvertTimestamp)?,
                    specification: new_campaign.create_event.specification,
                    pool_address: new_campaign.create_event.pool,
                    rewards: new_campaign
                        .create_event
                        .rewards
                        .into_iter()
                        .map(|reward| IndexedSubgraphReward {
                            token: reward.token.id,
                            amount: reward.amount,
                        })
                        .collect(),
                });
            }

            if last_id.is_zero() {
                break;
            }
        }

        Ok(indexed_subgraph_campaigns)
    }
}

// #[cfg(test)]
// mod test {
//     use super::*;

//     #[test]
//     fn test_metrom_deployment_tx_query() {
//         let operation = MetromDeploymentTxQuery::build(());
//         assert_eq!(
//             operation.query,
//             "query MetromDeploymentTxQuery {\n  metroms(first: 1) {\n    transaction {\n      blockNumber\n      timestamp\n    }\n  }\n}\n\n"
//         );
//     }

//     #[test]
//     fn test_block_at_timestamp_query() {
//         let operation = NewCampaignsInRangeQuery::build(NewCampaignsInRangeVariables {
//             from_block: Some("100".parse::<BigUint>().unwrap()),
//             to_block: Some("200".parse::<BigUint>().unwrap()),
//             last_id: Some(
//                 "0x0000000000000000000000000000000000000000000000000000000000000000"
//                     .parse::<Bytes32>()
//                     .unwrap(),
//             ),
//             page_size: 10,
//         });
//         assert_eq!(
//             operation.query,
//             "query NewCampaignsInRangeQuery($fromBlock: BigInt, $toBlock: BigInt, $pageSize: Int!, $lastId: Bytes) {\n  campaigns(first: $pageSize, orderBy: id, orderDirection: asc, where: {id_gt: $lastId, transaction_: {blockNumber_gt: $fromBlock, blockNumber_lte: $toBlock, }, }) {\n    id\n    createEvent {\n      transaction {\n        timestamp\n      }\n      from\n      to\n      pool\n      specification\n      rewards {\n        token {\n          id\n        }\n        amount\n      }\n    }\n  }\n}\n\n"
//         );
//         assert_eq!(
//             serde_json::to_string(&operation.variables).unwrap(),
//             "{\"fromBlock\":\"100\",\"toBlock\":\"200\",\"pageSize\":10,\"lastId\":\"0x0000000000000000000000000000000000000000000000000000000000000000\"}"
//         );
//     }
// }
