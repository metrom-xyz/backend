use alloy::primitives::Bytes;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    types::serde::{SerdeAddress, SerdeBytes, SerdeI256, SerdeU256},
    utils::{humanize_i256, u256_to_naive_date_time},
};

use crate::{
    clients::gql::{GqlClient, GqlClientError},
    gql::{PAGE_SIZE, swaps_subgraph_schema as schema, utils::check_subgraph_ready},
    traits::{
        DataSource, Update,
        amm::{AmmPoolSwap, SwapsAmmDataSource},
    },
    utils::sort_updates_by_id_asc,
};

// swaps in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "swaps-subgraph", graphql_type = "Swap")]
struct Swap {
    id: SerdeBytes,
    timestamp: SerdeU256,
    from: SerdeAddress,
    token_delta: SerdeI256,
}

#[derive(QueryVariables, Debug)]
struct PoolSwapsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "swaps-subgraph",
    graphql_type = "Query",
    variables = "PoolSwapsInRangeVariables"
)]
struct PoolSwapsInRangeQuery {
    #[arguments(
        first: $page_size,
        where: { id_gt: $last_id, timestamp_gt: $from, timestamp_lte: $to }
    )]
    swaps: Vec<Swap>,
}

pub struct SwapsSubgraphClient {
    client: GqlClient,
}

impl SwapsSubgraphClient {
    pub fn new(url: String) -> Result<Self, GqlClientError> {
        Ok(Self {
            client: GqlClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for SwapsSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

#[async_trait::async_trait]
impl SwapsAmmDataSource for SwapsSubgraphClient {
    async fn fetch_swaps_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
        token_decimals: i32,
    ) -> anyhow::Result<Vec<Update<AmmPoolSwap>>> {
        if to <= from {
            anyhow::bail!("Invalid range {to} <= {from}");
        }

        let page_size = PAGE_SIZE / 3;

        let from = from.and_utc().timestamp();
        let from = Some(SerdeU256(from.try_into()?));

        let to = to.and_utc().timestamp();
        let to = Some(SerdeU256(to.try_into()?));

        let mut last_id = Bytes::new();

        let mut swaps = vec![];
        loop {
            let subgraph_swaps = self
                .client
                .query(PoolSwapsInRangeQuery::build(PoolSwapsInRangeVariables {
                    from,
                    to,
                    page_size: page_size as i32,
                    last_id: Some(last_id.clone().into()),
                }))
                .await?
                .swaps;

            last_id = if subgraph_swaps.len() < page_size {
                Bytes::new()
            } else {
                subgraph_swaps.last().unwrap().id.0.clone()
            };

            for subgraph_swap in subgraph_swaps.into_iter() {
                swaps.push(Update {
                    id: subgraph_swap.id.0,
                    timestamp: u256_to_naive_date_time(subgraph_swap.timestamp.0)?,
                    event: AmmPoolSwap {
                        from: subgraph_swap.from.0,
                        token_delta: humanize_i256(
                            subgraph_swap.token_delta.0,
                            token_decimals as u8,
                        )?,
                    },
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(sort_updates_by_id_asc(swaps)?)
    }
}
