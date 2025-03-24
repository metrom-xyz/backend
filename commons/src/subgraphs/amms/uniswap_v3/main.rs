use std::time::Duration;

use alloy::primitives::{Bytes, I256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use tracing::Instrument;

use crate::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{
        amms::{
            ActiveTick, ActiveTickAndLiquidityInRange, AmmSubgraphClient,
            ConcentratedAmmSubgraphClient, LiquidityInRange, Tick,
        },
        uniswap_v3_amm_subgraph_schema as schema, SerdeAddress, SerdeBytes, SerdeI256, SerdeU256,
        SortableUpdate,
    },
    types::{amm_pool_id::AmmPoolId, updates::Update},
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};

use super::super::{ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolUpdateEvent};

// common query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-subgraph", graphql_type = "Tick")]
pub struct SubgraphTick {
    pub idx: SerdeI256,
    pub liquidity_net: SerdeI256,
}

// pool tick at block query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-subgraph", graphql_type = "Pool")]
struct PoolTickAtBlock {
    tick: SerdeI256,
}

#[derive(QueryVariables, Debug)]
struct PoolTickAtBlockVariables {
    block: i32,
    pool: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "uniswap-v3-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolTickAtBlockVariables"
)]
struct PoolTickAtBlockQuery {
    #[arguments(id: $pool, block: { number: $block })]
    pool: Option<PoolTickAtBlock>,
}

// initial campaign positions query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-subgraph", graphql_type = "Position")]
struct InitialCampaignPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    lower_tick: SerdeI256,
    upper_tick: SerdeI256,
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
    schema = "uniswap-v3-amm-subgraph",
    graphql_type = "Query",
    variables = "InitialCampaignPositionsVariables"
)]
struct InitialCampaignPositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: {
            pool: $pool,
            id_gt: $last_id,
            liquidity_gt: $liquidity_gt,
            // FIXME: for now direct positions are ignored, address this once direct
            // positions are supported
            direct: false
        }
    )]
    positions: Vec<InitialCampaignPosition>,
}

// pool updates in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-subgraph", graphql_type = "Position")]
struct LiquidityChangeEventPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    direct: bool,
    lower_tick: SerdeI256,
    upper_tick: SerdeI256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-subgraph", graphql_type = "LiquidityChange")]
struct LiquidityChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    delta: SerdeI256,
    position: LiquidityChangeEventPosition,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-subgraph", graphql_type = "Position")]
struct LiquidityTransferEventPosition {
    id: SerdeBytes,
    direct: bool,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-subgraph", graphql_type = "LiquidityTransfer")]
struct LiquidityTransfer {
    id: SerdeBytes,
    timestamp: SerdeU256,
    position: LiquidityTransferEventPosition,
    to: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-subgraph", graphql_type = "TickMovingSwap")]
struct TickMovingSwap {
    id: SerdeBytes,
    timestamp: SerdeU256,
    new_tick: SerdeI256,
}

#[derive(QueryVariables, Debug)]
struct PoolEventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_liquidity_change_id: Option<SerdeBytes>,
    last_liquidity_transfer_id: Option<SerdeBytes>,
    last_tick_update_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "uniswap-v3-amm-subgraph",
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
            position_: { pool: $pool },
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    liquidity_transfers: Vec<LiquidityTransfer>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_tick_update_id,
            pool: $pool,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    tick_moving_swaps: Vec<TickMovingSwap>,
}

// current tick query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-subgraph", graphql_type = "Pool")]
struct SubgraphPool {
    tick: SerdeI256,
    liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PoolTickVariables {
    pool: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "uniswap-v3-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolTickVariables"
)]
struct PoolTickQuery {
    #[arguments(id: $pool)]
    pool: Option<SubgraphPool>,
}

// ticks just outside range query

#[derive(QueryVariables, Debug)]
struct PoolLowerTickVariables {
    pool: Option<String>,
    lower_idx: Option<SerdeI256>,
    liquidity_net_not: Option<SerdeI256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "uniswap-v3-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolLowerTickVariables"
)]
struct PoolLowerTickQuery {
    #[arguments(
        first: 1,
        orderBy: idx,
        orderDirection: desc,
        where: {
            pool: $pool,
            idx_lt: $lower_idx,
            liquidityNet_not: $liquidity_net_not
        }
    )]
    ticks: Vec<SubgraphTick>,
}

// ticks in range query

#[derive(QueryVariables, Debug)]
struct PoolTicksInRangeVariables {
    pool: Option<String>,
    lower_idx: Option<SerdeI256>,
    upper_idx: Option<SerdeI256>,
    liquidity_net_not: Option<SerdeI256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "uniswap-v3-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolTicksInRangeVariables"
)]
struct PoolTicksInRangeQuery {
    #[arguments(
        first: 1000,
        where: {
            pool: $pool,
            idx_gte: $lower_idx,
            idx_lte: $upper_idx,
            liquidityNet_not: $liquidity_net_not
        }
    )]
    ticks: Vec<SubgraphTick>,
}

pub struct UniswapV3SubgraphClient {
    dex: String,
    client: SubgraphClient,
    page_size: usize,
}

impl UniswapV3SubgraphClient {
    pub fn new(
        dex: String,
        url: String,
        timeout: Duration,
        max_rps: u32,
        page_size: usize,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            dex,
            client: SubgraphClient::new(url, timeout, max_rps)?,
            page_size,
        })
    }
}

impl AmmSubgraphClient for UniswapV3SubgraphClient {
    fn dex(&self) -> String {
        self.dex.clone()
    }
}

#[async_trait::async_trait]
impl ConcentratedAmmSubgraphClient for UniswapV3SubgraphClient {
    async fn fetch_pool_tick_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<i32> {
        let pool = pool_id.encode_hex_with_prefix();

        let tick = self
            .client
            .query(PoolTickAtBlockQuery::build(PoolTickAtBlockVariables {
                block: block_number as i32,
                pool: pool.clone().into(),
            }))
            .in_current_span()
            .await?
            .pool
            .with_context(|| format!("No pool {pool}"))?
            .tick
            .0;

        let tick: i32 = tick.try_into()?;

        Ok(tick)
    }

    async fn fetch_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<Vec<ConcentratedAmmPoolLiquidityPosition>> {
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
                positions.push(ConcentratedAmmPoolLiquidityPosition {
                    id: initial_position.id.0,
                    owner: initial_position.owner.0,
                    liquidity: initial_position.liquidity.0,
                    direct: false,
                    lower_tick: initial_position.lower_tick.0.try_into()?,
                    upper_tick: initial_position.upper_tick.0.try_into()?,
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
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>> {
        if to <= from {
            return Err(anyhow::anyhow!(
                "Invalid range given: to ({to}) is befor or same of from ({from})"
            )
            .into());
        }

        let page_size = self.page_size / 3;

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let mut last_liquidity_transfer_id = Bytes::new();
        let mut last_liquidity_change_id = Bytes::new();
        let mut last_tick_update_id = Bytes::new();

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
                    last_tick_update_id: Some(last_tick_update_id.clone().into()),
                }))
                .in_current_span()
                .await?;

            if let Some(last) = response.liquidity_changes.last() {
                last_liquidity_change_id = last.id.0.clone();
            }
            if let Some(last) = response.liquidity_transfers.last() {
                last_liquidity_transfer_id = last.id.0.clone();
            }
            if let Some(last) = response.tick_moving_swaps.last() {
                last_tick_update_id = last.id.0.clone();
            }

            let should_break = response.liquidity_changes.len() < page_size
                && response.liquidity_transfers.len() < page_size
                && response.tick_moving_swaps.len() < page_size;

            for liquidity_change in response.liquidity_changes.into_iter() {
                if !liquidity_change.position.direct {
                    updates.push(SortableUpdate {
                        id: liquidity_change.id.0,
                        update: Update {
                            timestamp: u256_to_naive_date_time(liquidity_change.timestamp.0)?,
                            event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                                position_id: liquidity_change.position.id.0,
                                owner: liquidity_change.position.owner.0,
                                lower_tick: liquidity_change.position.lower_tick.0.try_into()?,
                                upper_tick: liquidity_change.position.upper_tick.0.try_into()?,
                                direct: false,
                                delta: liquidity_change.delta.0,
                            },
                        },
                    });
                }
            }

            for liquidity_transfer in response.liquidity_transfers.into_iter() {
                if !liquidity_transfer.position.direct {
                    updates.push(SortableUpdate {
                        id: liquidity_transfer.id.0,
                        update: Update {
                            timestamp: u256_to_naive_date_time(liquidity_transfer.timestamp.0)?,
                            event: ConcentratedAmmPoolUpdateEvent::LiquidityTransfer {
                                position_id: liquidity_transfer.position.id.0,
                                to: liquidity_transfer.to.0,
                            },
                        },
                    });
                }
            }

            for tick_moving_swap in response.tick_moving_swaps.into_iter() {
                updates.push(SortableUpdate {
                    id: tick_moving_swap.id.0,
                    update: Update {
                        timestamp: u256_to_naive_date_time(tick_moving_swap.timestamp.0)?,
                        event: ConcentratedAmmPoolUpdateEvent::TickChange(
                            tick_moving_swap.new_tick.0.try_into()?,
                        ),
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

    async fn fetch_pool_active_tick(&self, pool_id: AmmPoolId) -> anyhow::Result<ActiveTick> {
        let pool = self
            .client
            .query(PoolTickQuery::build(PoolTickVariables {
                pool: pool_id.encode_hex_with_prefix().into(),
            }))
            .await?
            .pool;

        if let Some(pool) = pool {
            Ok(ActiveTick {
                idx: pool.tick.0.try_into()?,
                liquidity: pool.liquidity.0,
            })
        } else {
            Err(anyhow::anyhow!("No pool with id {pool_id}"))
        }
    }

    async fn fetch_pool_ticks_in_range(
        &self,
        pool_id: AmmPoolId,
        lower_idx: i32,
        upper_idx: i32,
    ) -> anyhow::Result<Vec<Tick>> {
        let subgraph_ticks = self
            .client
            .query(PoolTicksInRangeQuery::build(PoolTicksInRangeVariables {
                pool: pool_id.encode_hex_with_prefix().into(),
                lower_idx: Some(SerdeI256(lower_idx.try_into()?)),
                upper_idx: Some(SerdeI256(upper_idx.try_into()?)),
                liquidity_net_not: Some(SerdeI256(I256::ZERO)),
            }))
            .await?
            .ticks;

        let mut ticks = Vec::with_capacity(subgraph_ticks.len());
        for subgraph_tick in subgraph_ticks.into_iter() {
            ticks.push(Tick {
                idx: subgraph_tick.idx.0.try_into()?,
                liquidity_net: subgraph_tick.liquidity_net.0,
            });
        }

        Ok(ticks)
    }

    async fn fetch_active_tick_and_liquidity_in_range(
        &self,
        pool_id: AmmPoolId,
        lower_idx: i32,
        upper_idx: i32,
    ) -> anyhow::Result<ActiveTickAndLiquidityInRange> {
        let active_tick = self.fetch_pool_active_tick(pool_id).await?;

        let (lower_range_idx, upper_range_idx) = if active_tick.idx <= lower_idx {
            (active_tick.idx, upper_idx)
        } else if active_tick.idx >= lower_idx {
            (lower_idx, active_tick.idx)
        } else {
            (lower_idx, upper_idx)
        };

        let mut lower_ticks_just_outside_range = self
            .client
            .query(PoolLowerTickQuery::build(PoolLowerTickVariables {
                pool: pool_id.encode_hex_with_prefix().into(),
                lower_idx: Some(SerdeI256(lower_range_idx.try_into()?)),
                liquidity_net_not: Some(SerdeI256(I256::ZERO)),
            }))
            .await?;

        let lower_tick_just_outside_range =
            if let Some(lower_tick) = lower_ticks_just_outside_range.ticks.pop() {
                lower_tick
            } else {
                return Ok(ActiveTickAndLiquidityInRange {
                    active_tick,
                    liquidity_in_range: LiquidityInRange {
                        from: lower_idx,
                        to: upper_idx,
                        liquidity: U256::ZERO,
                    },
                });
            };

        let mut ticks_in_range = self
            .fetch_pool_ticks_in_range(pool_id, lower_range_idx, upper_range_idx)
            .await?;

        ticks_in_range.sort_by_key(|t| t.idx);

        let mut liquidity_in_range = lower_tick_just_outside_range.liquidity_net.0;

        let mut ticks = vec![Tick {
            idx: lower_tick_just_outside_range.idx.0.try_into()?,
            liquidity_net: lower_tick_just_outside_range.liquidity_net.0,
        }];
        ticks.extend(ticks_in_range.into_iter());

        for tick in ticks.into_iter() {
            liquidity_in_range += tick.liquidity_net;
        }

        let liquidity_in_range: U256 = liquidity_in_range.try_into()?;

        Ok(ActiveTickAndLiquidityInRange {
            active_tick,
            liquidity_in_range: LiquidityInRange {
                from: lower_idx,
                to: upper_idx,
                liquidity: liquidity_in_range,
            },
        })
    }
}

#[cfg(test)]
mod test {
    use std::time::Duration;

    use alloy::primitives::Address;
    use chrono::Utc;
    use serde_json::json;
    use wiremock::{matchers::method, Mock, MockServer, ResponseTemplate};

    use super::*;

    #[tokio::test]
    async fn test_pool_updates_sorting() {
        let mock_server = MockServer::start().await;

        // in the following answer we don't care about the transaction timestamp,
        // since the ordering is exclusively done by event id
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!(
                {
                    "data": {
                        "liquidityChanges": [
                            {
                                "id": "0x01",
                                "timestamp": "1728016367",
                                "delta": "63264451473160",
                                "position": {
                                    "id": "0x01",
                                    "owner": "0x0000000000000000000000000000000000000001",
                                    "direct": false,
                                    "lowerTick": "253287",
                                    "upperTick": "253307"
                                }
                            },
                            {
                                "id": "0x05",
                                "timestamp": "1728016367",
                                "delta": "66683484",
                                "position": {
                                    "id": "0x02",
                                    "owner": "0x0000000000000000000000000000000000000002",
                                    "direct": false,
                                    "lowerTick": "253288",
                                    "upperTick": "2533190"
                                }
                            },
                        ],
                        "liquidityTransfers": [
                            {
                                "id": "0x03",
                                "timestamp": "1728016367",
                                "to": "0x0000000000000000000000000000000000000090",
                                "position": {
                                    "id": "0x01",
                                    "direct": false,
                                }
                            },
                        ],
                        "tickMovingSwaps": [
                            {
                                "id": "0x02",
                                "timestamp": "1728016367",
                                "newTick": "276224"
                            },
                            {
                                "id": "0x08",
                                "timestamp": "1728016367",
                                "newTick": "73263"
                            }
                        ]
                    }
                }
            )))
            .up_to_n_times(1)
            .mount(&mock_server)
            .await;

        let updates = UniswapV3SubgraphClient::new(
            "foo".into(),
            mock_server.uri(),
            Duration::from_secs(2),
            5,
            100,
        )
        .unwrap()
        .fetch_pool_updates_in_range(
            AmmPoolId::Address(Address::ZERO),
            Utc::now().naive_utc(),
            Utc::now().naive_utc(),
        )
        .await
        .unwrap();

        assert_eq!(updates.len(), 5);

        let mut updates = updates.into_iter();
        assert!(matches!(
            updates.next().unwrap().event,
            ConcentratedAmmPoolUpdateEvent::LiquidityChange { position_id: id, owner: _, lower_tick: _, upper_tick: _, direct: _, delta: _ }
                if id == "0x01".parse::<Bytes>().unwrap()
        ));
        assert!(matches!(
            updates.next().unwrap().event,
            ConcentratedAmmPoolUpdateEvent::TickChange(new_tick) if new_tick == 276224
        ));
        assert!(matches!(
            updates.next().unwrap().event,
            ConcentratedAmmPoolUpdateEvent::LiquidityTransfer { position_id, to }
                if position_id == "0x01".parse::<Bytes>().unwrap() && to == "0x0000000000000000000000000000000000000090".parse::<Address>().unwrap()
        ));
        assert!(matches!(
            updates.next().unwrap().event,
            ConcentratedAmmPoolUpdateEvent::LiquidityChange { position_id: id, owner: _, lower_tick: _, upper_tick: _, direct: _, delta: _ }
                if id == "0x02".parse::<Bytes>().unwrap()
        ));
        assert!(matches!(
            updates.next().unwrap().event,
            ConcentratedAmmPoolUpdateEvent::TickChange(new_tick) if new_tick == 73263
        ));
    }

    #[test]
    fn test_pool_tick_at_block_query() {
        let operation = PoolTickAtBlockQuery::build(PoolTickAtBlockVariables {
            pool: "0x0000000000000000000000000000000000000001".into(),
            block: 123,
        });
        assert_eq!(
            operation.query,
            "query PoolTickAtBlockQuery($block: Int!, $pool: ID!) {\n  pool(id: $pool, block: {number: $block}) {\n    tick\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"block\":123,\"pool\":\"0x0000000000000000000000000000000000000001\"}"
        );
    }

    #[test]
    fn test_initial_campaign_positions_query() {
        let operation = InitialCampaignPositionsQuery::build(InitialCampaignPositionsVariables {
            pool: "0x0000000000000000000000000000000000000001".into(),
            block: 123,
            page_size: 10,
            last_id: Some(SerdeBytes(
                "0x0000000000000000000000000000000000000000000000000000000000000000"
                    .parse::<Bytes>()
                    .unwrap(),
            )),
            liquidity_gt: Some(U256::ZERO.into()),
        });
        assert_eq!(
            operation.query,
            "query InitialCampaignPositionsQuery($block: Int!, $pageSize: Int!, $pool: String!, $liquidityGt: BigInt, $lastId: Bytes) {\n  positions(block: {number: $block}, first: $pageSize, where: {pool: $pool, id_gt: $lastId, liquidity_gt: $liquidityGt, direct: false}) {\n    id\n    owner\n    lowerTick\n    upperTick\n    liquidity\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"block\":123,\"pageSize\":10,\"pool\":\"0x0000000000000000000000000000000000000001\",\"liquidityGt\":\"0\",\"lastId\":\"0x0000000000000000000000000000000000000000000000000000000000000000\"}"
        );
    }

    #[test]
    fn test_pool_updates_in_range_query() {
        let operation = PoolEventsInRangeQuery::build(PoolEventsInRangeVariables {
            pool: "0x0000000000000000000000000000000000000001".into(),
            from: Some(SerdeU256("123".parse::<U256>().unwrap())),
            to: Some(SerdeU256("125".parse::<U256>().unwrap())),
            page_size: 10,
            last_liquidity_change_id: Some(SerdeBytes(Bytes::new())),
            last_liquidity_transfer_id: Some(SerdeBytes(Bytes::new())),
            last_tick_update_id: Some(SerdeBytes(Bytes::new())),
        });
        assert_eq!(
            operation.query,
            "query PoolEventsInRangeQuery($from: BigInt, $to: BigInt, $pageSize: Int!, $pool: String!, $lastLiquidityChangeId: Bytes, $lastLiquidityTransferId: Bytes, $lastTickUpdateId: Bytes) {\n  liquidityChanges(first: $pageSize, where: {id_gt: $lastLiquidityChangeId, position_: {pool: $pool}, timestamp_gt: $from, timestamp_lte: $to}) {\n    id\n    timestamp\n    delta\n    position {\n      id\n      owner\n      direct\n      lowerTick\n      upperTick\n    }\n  }\n  liquidityTransfers(first: $pageSize, where: {id_gt: $lastLiquidityTransferId, position_: {pool: $pool}, timestamp_gt: $from, timestamp_lte: $to}) {\n    id\n    timestamp\n    position {\n      id\n      direct\n    }\n    to\n  }\n  tickMovingSwaps(first: $pageSize, where: {id_gt: $lastTickUpdateId, pool: $pool, timestamp_gt: $from, timestamp_lte: $to}) {\n    id\n    timestamp\n    newTick\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"from\":\"123\",\"to\":\"125\",\"pageSize\":10,\"pool\":\"0x0000000000000000000000000000000000000001\",\"lastLiquidityChangeId\":\"0x\",\"lastLiquidityTransferId\":\"0x\",\"lastTickUpdateId\":\"0x\"}"
        );
    }
}
