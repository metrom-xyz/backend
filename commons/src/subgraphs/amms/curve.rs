use std::time::Duration;

use alloy::primitives::{Bytes, U256};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use tracing::Instrument;

use crate::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{
        amms::{AmmSubgraphClient, FullRangeAmmSubgraphClient},
        curve_amm_subgraph_schema as schema, SerdeAddress, SerdeBytes, SerdeI256, SerdeU256,
        SortableUpdate,
    },
    types::{
        amm_pool_id::AmmPoolId,
        positions::FullRangeAmmPoolLiquidityPosition,
        updates::{FullRangeAmmPoolUpdateEvent, Update},
    },
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};

// initial campaign positions query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-amm-subgraph", graphql_type = "Position")]
struct InitialCampaignPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct InitialCampaignPositionsVariables {
    block: i32,
    page_size: i32,
    pool: String,
    liquidity_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "curve-amm-subgraph",
    graphql_type = "Query",
    variables = "InitialCampaignPositionsVariables"
)]
struct InitialCampaignPositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { pool: $pool, id_gt: $last_id, liquidity_gt: $liquidity_gt }
    )]
    positions: Vec<InitialCampaignPosition>,
}

// pool updates in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-amm-subgraph", graphql_type = "Position")]
struct LiquidityChangeEventPosition {
    owner: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-amm-subgraph", graphql_type = "LiquidityChange")]
struct LiquidityChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    delta: SerdeI256,
    position: LiquidityChangeEventPosition,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "curve-amm-subgraph", graphql_type = "LiquidityTransfer")]
struct LiquidityTransfer {
    id: SerdeBytes,
    timestamp: SerdeU256,
    from: SerdeAddress,
    to: SerdeAddress,
    amount: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PoolEventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_liquidity_change_id: Option<SerdeBytes>,
    last_liquidity_transfer_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "curve-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolEventsInRangeVariables"
)]
struct PoolEventsInRangeQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_change_id,
            position_: { pool: $pool },
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    liquidity_changes: Vec<LiquidityChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_transfer_id,
            pool: $pool,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    liquidity_transfers: Vec<LiquidityTransfer>,
}

pub struct CurveSubgraphClient {
    client: SubgraphClient,
    page_size: usize,
}

impl CurveSubgraphClient {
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
}

impl AmmSubgraphClient for CurveSubgraphClient {
    fn dex(&self) -> String {
        "Curve".into()
    }
}

#[async_trait::async_trait]
impl FullRangeAmmSubgraphClient for CurveSubgraphClient {
    async fn fetch_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<Vec<FullRangeAmmPoolLiquidityPosition>> {
        let mut last_id = Bytes::new();

        let mut positions = vec![];
        loop {
            let initial_positions = self
                .client
                .query(InitialCampaignPositionsQuery::build(
                    InitialCampaignPositionsVariables {
                        block: block_number as i32,
                        page_size: self.page_size as i32,
                        pool: pool_id.encode_hex_with_prefix(),
                        last_id: Some(last_id.into()),
                        liquidity_gt: Some(U256::ZERO.into()),
                    },
                ))
                .in_current_span()
                .await?
                .positions;

            last_id = if initial_positions.len() < self.page_size {
                Bytes::new()
            } else {
                initial_positions.last().unwrap().id.0.clone()
            };

            for initial_position in initial_positions.into_iter() {
                positions.push(FullRangeAmmPoolLiquidityPosition {
                    owner: initial_position.owner.0,
                    liquidity: initial_position.liquidity.0,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    async fn fetch_pool_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<FullRangeAmmPoolUpdateEvent>>> {
        if to <= from {
            anyhow::bail!("Invalid range given: to ({to}) is befor or same of from ({from})");
        }

        let page_size = self.page_size / 3;

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let mut last_liquidity_transfer_id = Bytes::new();
        let mut last_liquidity_change_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let response = self
                .client
                .query(PoolEventsInRangeQuery::build(PoolEventsInRangeVariables {
                    from,
                    to,
                    page_size: self.page_size as i32,
                    pool: pool_id.encode_hex_with_prefix(),
                    last_liquidity_change_id: Some(last_liquidity_change_id.clone().into()),
                    last_liquidity_transfer_id: Some(last_liquidity_transfer_id.clone().into()),
                }))
                .in_current_span()
                .await?;

            if let Some(last) = response.liquidity_changes.last() {
                last_liquidity_change_id = last.id.0.clone();
            }
            if let Some(last) = response.liquidity_transfers.last() {
                last_liquidity_transfer_id = last.id.0.clone();
            }

            let should_break = response.liquidity_changes.len() < page_size
                && response.liquidity_transfers.len() < page_size;

            for liquidity_change in response.liquidity_changes.into_iter() {
                updates.push(SortableUpdate {
                    id: liquidity_change.id.0,
                    update: Update {
                        timestamp: u256_to_naive_date_time(liquidity_change.timestamp.0)?,
                        event: FullRangeAmmPoolUpdateEvent::LiquidityChange {
                            owner: liquidity_change.position.owner.0,
                            delta: liquidity_change.delta.0,
                        },
                    },
                });
            }

            for liquidity_transfer in response.liquidity_transfers.into_iter() {
                updates.push(SortableUpdate {
                    id: liquidity_transfer.id.0,
                    update: Update {
                        timestamp: u256_to_naive_date_time(liquidity_transfer.timestamp.0)?,
                        event: FullRangeAmmPoolUpdateEvent::LiquidityTransfer {
                            from: liquidity_transfer.from.0,
                            to: liquidity_transfer.to.0,
                            amount: liquidity_transfer.amount.0,
                        },
                    },
                });
            }

            if should_break {
                break;
            }
        }

        updates.sort_by_key(|update| update.id.clone());

        Ok(updates
            .into_iter()
            .map(|sortable| sortable.update)
            .collect())
    }
}
