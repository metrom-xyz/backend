use alloy::primitives::{ruint::FromUintError, Address, B256, U256};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{metrom_subgraph_schema as schema, SerdeAddress, SerdeB256, SerdeU256},
    types::LightBlock,
    utils::{u256_to_naive_date_time, NaiveDateTimeFromU256Error},
};
use thiserror::Error;

use super::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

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
#[cynic(schema = "metrom-subgraph", graphql_type = "CreateCampaignEvent")]
struct NewCampaignCreateEvent {
    transaction: NewCampaignCreateTransaction,
    from: SerdeU256,
    to: SerdeU256,
    pool: SerdeAddress,
    specification: SerdeB256,
    rewards: Vec<NewCampaignReward>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "metrom-subgraph", graphql_type = "Campaign")]
struct NewCampaign {
    id: SerdeB256,
    create_event: NewCampaignCreateEvent,
}

#[derive(QueryVariables, Debug)]
struct NewCampaignsInRangeVariables {
    from_block: Option<SerdeU256>,
    to_block: Option<SerdeU256>,
    page_size: i32,
    last_id: Option<SerdeB256>,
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
            creationBlockNumber_gt: $from_block,
            creationBlockNumber_lte: $to_block
        }
    )]
    campaigns: Vec<NewCampaign>,
}

#[derive(Clone, Debug)]
pub struct IndexedSubgraphReward {
    pub token: Address,
    pub amount: U256,
}

#[derive(Clone, Debug)]
pub struct IndexedSubgraphCampaign {
    pub id: B256,
    pub created_at: NaiveDateTime,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub specification: B256,
    pub pool_address: Address,
    pub rewards: Vec<IndexedSubgraphReward>,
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
    ConvertBlocknumber(FromUintError<i64>),
    #[error("Error while converting timestamp to i64")]
    ConvertTimestamp(NaiveDateTimeFromU256Error),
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
        let mut last_id = B256::ZERO;

        loop {
            let new_campaigns = self
                .0
                .query(NewCampaignsInRangeQuery::build(
                    NewCampaignsInRangeVariables {
                        from_block: Some(SerdeU256(U256::from(from_block))),
                        to_block: Some(SerdeU256(U256::from(to_block))),
                        page_size: SUBGRAPH_PAGE_SIZE,
                        last_id: Some(SerdeB256(last_id)),
                    },
                ))
                .await
                .map_err(FetchNewCampaignsInRangeError::Query)?
                .campaigns;

            last_id = if new_campaigns.len() < SUBGRAPH_PAGE_SIZE as usize {
                B256::ZERO
            } else {
                new_campaigns.last().unwrap().id.0
            };

            for new_campaign in new_campaigns.into_iter() {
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
                    specification: new_campaign.create_event.specification.0,
                    pool_address: new_campaign.create_event.pool.0,
                    rewards: new_campaign
                        .create_event
                        .rewards
                        .into_iter()
                        .map(|reward| IndexedSubgraphReward {
                            token: reward.token.id.0,
                            amount: reward.amount.0,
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
            last_id: Some(SerdeB256(
                "0x0000000000000000000000000000000000000000000000000000000000000000"
                    .parse::<B256>()
                    .unwrap(),
            )),
            page_size: 10,
        });
        assert_eq!(
            operation.query,
            "query NewCampaignsInRangeQuery($fromBlock: BigInt, $toBlock: BigInt, $pageSize: Int!, $lastId: Bytes) {\n  campaigns(first: $pageSize, orderBy: id, orderDirection: asc, where: {id_gt: $lastId, creationBlockNumber_gt: $fromBlock, creationBlockNumber_lte: $toBlock}) {\n    id\n    createEvent {\n      transaction {\n        timestamp\n      }\n      from\n      to\n      pool\n      specification\n      rewards {\n        token {\n          id\n        }\n        amount\n      }\n    }\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"fromBlock\":\"100\",\"toBlock\":\"200\",\"pageSize\":10,\"lastId\":\"0x0000000000000000000000000000000000000000000000000000000000000000\"}"
        );
    }
}
