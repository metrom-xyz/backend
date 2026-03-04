use alloy::primitives::{Bytes, U256};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    types::{
        address::Address,
        serde::{SerdeAddress, SerdeBytes, SerdeU256},
    },
    utils::u256_to_naive_date_time,
};
use metrom_data_sources::{
    GqlClient, GqlClientError, check_subgraph_ready, sort_updates_by_id_asc,
    traits::{DataSource, Update},
};

use crate::data_sources::{PAGE_SIZE, chateau_subgraph_schema as schema};

// positions query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "chateau-subgraph", graphql_type = "Event")]
struct SubgraphEvent {
    id: SerdeBytes,
    timestamp: SerdeU256,
    from: SerdeAddress,
    burn: bool,
    amount: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct EventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "chateau-subgraph",
    graphql_type = "Query",
    variables = "EventsInRangeVariables"
)]
struct EventsInRangeQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_id, timestamp_gt: $from, timestamp_lte: $to }
    )]
    events: Vec<SubgraphEvent>,
}

#[derive(Debug)]
pub struct MintOrBurn {
    pub from: Address,
    pub burn: bool,
    pub amount: U256,
}

pub struct ChateauSubgraphClient {
    client: GqlClient,
}

#[async_trait::async_trait]
impl DataSource for ChateauSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

impl ChateauSubgraphClient {
    pub fn new(url: String) -> Result<Self, GqlClientError> {
        Ok(Self {
            client: GqlClient::new(url)?,
        })
    }

    pub async fn fetch_events_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<MintOrBurn>>> {
        if to <= from {
            anyhow::bail!("Invalid range {to} <= {from}");
        }

        let from = from.and_utc().timestamp();
        let from = Some(SerdeU256(from.try_into()?));

        let to = to.and_utc().timestamp();
        let to = Some(SerdeU256(to.try_into()?));

        let mut last_id = Bytes::new();

        let mut events = vec![];
        loop {
            let subgraph_events = self
                .client
                .query(EventsInRangeQuery::build(EventsInRangeVariables {
                    from,
                    to,
                    page_size: PAGE_SIZE as i32,
                    last_id: Some(last_id.clone().into()),
                }))
                .await?
                .events;

            last_id = if subgraph_events.len() < PAGE_SIZE {
                Bytes::new()
            } else {
                subgraph_events.last().unwrap().id.0.clone()
            };

            for subgraph_event in subgraph_events {
                events.push(Update {
                    id: subgraph_event.id.0,
                    timestamp: u256_to_naive_date_time(subgraph_event.timestamp.0)?,
                    event: MintOrBurn {
                        from: subgraph_event.from.0,
                        burn: subgraph_event.burn,
                        amount: subgraph_event.amount.0,
                    },
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(sort_updates_by_id_asc(events)?)
    }
}

mockall::mock! {
    pub ChateauSubgraphClient {
        pub fn new(url: String) -> Result<Self, GqlClientError>;

        pub async fn fetch_events_in_range(
            &self,
            from: NaiveDateTime,
            to: NaiveDateTime,
        );
    }

    #[async_trait::async_trait]
    impl DataSource for ChateauSubgraphClient {
        async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool>;
    }
}
