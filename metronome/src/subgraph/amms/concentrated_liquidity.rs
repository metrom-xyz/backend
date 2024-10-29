use alloy::{
    hex::ToHexExt,
    primitives::{Address, Bytes, I256, U256},
};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{
        concentrated_liquidity_amm_subgraph_schema as schema, SerdeAddress, SerdeBytes, SerdeI256,
        SerdeU256,
    },
    types::amm::Amm,
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};

use crate::{
    db::campaigns::Position,
    subgraph::{
        FetchInitialCampaignPositionsError, FetchPoolTickAtBlockError, FetchPoolUpdatesInRangeError,
    },
    types::{ConcentratedPoolUpdatePayload, PoolUpdate},
};

use super::super::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

// pool tick at block query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Pool")]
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
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolTickAtBlockVariables"
)]
struct PoolTickAtBlockQuery {
    #[arguments(id: $pool, block: { number: $block })]
    pool: Option<PoolTickAtBlock>,
}

// initial campaign positions unrestricted query struct

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "Position"
)]
struct InitialCampaignPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    lower_tick: SerdeI256,
    upper_tick: SerdeI256,
    liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct UnrestrictedInitialCampaignPositionsVariables {
    block: i32,
    page_size: i32,
    pool: String,
    liquidity_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "Query",
    variables = "UnrestrictedInitialCampaignPositionsVariables"
)]
struct UnrestrictedInitialCampaignPositionsQuery {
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

// initial campaign positions with whitelist query struct

#[derive(QueryVariables, Debug)]
struct WhitelistedInitialCampaignPositionsVariables {
    block: i32,
    page_size: i32,
    pool: String,
    last_id: Option<SerdeBytes>,
    liquidity_gt: Option<SerdeU256>,
    whitelist: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "Query",
    variables = "WhitelistedInitialCampaignPositionsVariables"
)]
struct WhitelistedInitialCampaignPositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: {
            pool: $pool,
            id_gt: $last_id,
            liquidity_gt: $liquidity_gt,
            // FIXME: for now direct positions are ignored, address this once direct
            // positions are supported
            direct: false,
            owner_in: $whitelist
        }
    )]
    positions: Vec<InitialCampaignPosition>,
}

// initial campaign positions with blacklist query struct

#[derive(QueryVariables, Debug)]
struct BlacklistedInitialCampaignPositionsVariables {
    block: i32,
    page_size: i32,
    pool: String,
    last_id: Option<SerdeBytes>,
    liquidity_gt: Option<SerdeU256>,
    blacklist: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "Query",
    variables = "BlacklistedInitialCampaignPositionsVariables"
)]
struct BlacklistedInitialCampaignPositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: {
            pool: $pool,
            id_gt: $last_id,
            liquidity_gt: $liquidity_gt,
            // FIXME: for now direct positions are ignored, address this once direct
            // positions are supported
            direct: false,
            owner_not_in: $blacklist
        }
    )]
    positions: Vec<InitialCampaignPosition>,
}

// unrestricted pool updates in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "concentrated-liquidity-amm-subgraph", graphql_type = "Block")]
struct PoolEventBlock {
    timestamp: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "Transaction"
)]
struct PoolEventTransaction {
    block: PoolEventBlock,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "Position"
)]
struct PoolEventPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    direct: bool,
    lower_tick: SerdeI256,
    upper_tick: SerdeI256,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "LiquidityChange"
)]
struct LiquidityChange {
    id: SerdeBytes,
    transaction: PoolEventTransaction,
    delta: SerdeI256,
    position: PoolEventPosition,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "TickMovingSwap"
)]
struct TickMovingSwap {
    id: SerdeBytes,
    transaction: PoolEventTransaction,
    new_tick: SerdeI256,
}

#[derive(QueryVariables, Debug)]
struct UnrestrictedPoolEventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_liquidity_update_id: Option<SerdeBytes>,
    last_tick_update_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "Query",
    variables = "UnrestrictedPoolEventsInRangeVariables"
)]
struct UnrestrictedPoolEventsInRangeQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_update_id,
            position_: { pool: $pool },
            transaction_: { block_: { timestamp_gt: $from, timestamp_lte: $to } },
        }
    )]
    liquidity_changes: Vec<LiquidityChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_tick_update_id,
            pool: $pool,
            transaction_: { block_: { timestamp_gt: $from, timestamp_lte: $to } },
        }
    )]
    tick_moving_swaps: Vec<TickMovingSwap>,
}

// whitelisted pool updates in range query struct

#[derive(QueryVariables, Debug)]
struct WhitelistedPoolEventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_liquidity_update_id: Option<SerdeBytes>,
    last_tick_update_id: Option<SerdeBytes>,
    whitelist: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "Query",
    variables = "WhitelistedPoolEventsInRangeVariables"
)]
struct WhitelistedPoolEventsInRangeQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_update_id,
            position_: { pool: $pool, owner_in: $whitelist },
            transaction_: { block_: { timestamp_gt: $from, timestamp_lte: $to } },
        }
    )]
    liquidity_changes: Vec<LiquidityChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_tick_update_id,
            pool: $pool,
            transaction_: { block_: { timestamp_gt: $from, timestamp_lte: $to } },
        }
    )]
    tick_moving_swaps: Vec<TickMovingSwap>,
}

// blacklisted pool updates in range query struct

#[derive(QueryVariables, Debug)]
struct BlacklistedPoolEventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_liquidity_update_id: Option<SerdeBytes>,
    last_tick_update_id: Option<SerdeBytes>,
    blacklist: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "concentrated-liquidity-amm-subgraph",
    graphql_type = "Query",
    variables = "BlacklistedPoolEventsInRangeVariables"
)]
struct BlacklistedPoolEventsInRangeQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_update_id,
            position_: { pool: $pool, owner_not_in: $blacklist },
            transaction_: { block_: { timestamp_gt: $from, timestamp_lte: $to } },
        }
    )]
    liquidity_changes: Vec<LiquidityChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_tick_update_id,
            pool: $pool,
            transaction_: { block_: { timestamp_gt: $from, timestamp_lte: $to } },
        }
    )]
    tick_moving_swaps: Vec<TickMovingSwap>,
}

pub struct SortablePoolUpdate {
    pub id: Bytes,
    pub timestamp: NaiveDateTime,
    pub payload: ConcentratedPoolUpdatePayload,
}

pub struct ConcentratedLiquidityAmmSubgraphClient {
    pub dex: String,
    pub amm: Amm,
    client: SubgraphClient,
}

impl ConcentratedLiquidityAmmSubgraphClient {
    pub fn new<U: reqwest::IntoUrl + 'static>(
        dex: String,
        amm: Amm,
        url: U,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            dex,
            amm,
            client: SubgraphClient::new(url, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)?,
        })
    }

    pub async fn fetch_pool_tick_at_block(
        &self,
        block_number: i64,
        pool_address: Address,
    ) -> Result<I256, FetchPoolTickAtBlockError> {
        let pool = pool_address.encode_hex_with_prefix();

        Ok(self
            .client
            .query(PoolTickAtBlockQuery::build(PoolTickAtBlockVariables {
                block: block_number as i32,
                pool: pool.clone().into(),
            }))
            .await
            .map_err(FetchPoolTickAtBlockError::Query)?
            .pool
            .ok_or(FetchPoolTickAtBlockError::NoPool(pool))?
            .tick
            .0)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn fetch_initial_campaign_positions<'a>(
        &self,
        block_number: i64,
        pool_address: Address,
        whitelist: Option<&'a Vec<Address>>,
        blacklist: Option<&'a Vec<Address>>,
    ) -> Result<Vec<Position>, FetchInitialCampaignPositionsError> {
        let mut last_id = Bytes::new();

        let whitelist: Option<Vec<SerdeAddress>> = whitelist.map(|whitelist| {
            whitelist
                .iter()
                .map(|address| SerdeAddress(*address))
                .collect()
        });
        let blacklist: Option<Vec<SerdeAddress>> = blacklist.map(|blacklist| {
            blacklist
                .iter()
                .map(|address| SerdeAddress(*address))
                .collect()
        });

        let mut positions = vec![];
        loop {
            let initial_positions = if let Some(ref whitelist) = whitelist {
                self.client
                    .query(WhitelistedInitialCampaignPositionsQuery::build(
                        WhitelistedInitialCampaignPositionsVariables {
                            block: block_number as i32,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            pool: pool_address.encode_hex_with_prefix(),
                            last_id: Some(last_id.into()),
                            liquidity_gt: Some(U256::ZERO.into()),
                            whitelist: Some(whitelist.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchInitialCampaignPositionsError::Query)?
                    .positions
            } else if let Some(ref blacklist) = blacklist {
                self.client
                    .query(BlacklistedInitialCampaignPositionsQuery::build(
                        BlacklistedInitialCampaignPositionsVariables {
                            block: block_number as i32,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            pool: pool_address.encode_hex_with_prefix(),
                            last_id: Some(last_id.into()),
                            liquidity_gt: Some(U256::ZERO.into()),
                            blacklist: Some(blacklist.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchInitialCampaignPositionsError::Query)?
                    .positions
            } else {
                self.client
                    .query(UnrestrictedInitialCampaignPositionsQuery::build(
                        UnrestrictedInitialCampaignPositionsVariables {
                            block: block_number as i32,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            pool: pool_address.encode_hex_with_prefix(),
                            last_id: Some(last_id.into()),
                            liquidity_gt: Some(U256::ZERO.into()),
                        },
                    ))
                    .await
                    .map_err(FetchInitialCampaignPositionsError::Query)?
                    .positions
            };

            last_id = if initial_positions.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                initial_positions.last().unwrap().id.0.clone()
            };

            for initial_position in initial_positions.into_iter() {
                positions.push(Position {
                    id: initial_position.id.0,
                    owner: initial_position.owner.0,
                    liquidity: initial_position.liquidity.0,
                    direct: Some(false),
                    lower_tick: Some(initial_position.lower_tick.0),
                    upper_tick: Some(initial_position.upper_tick.0),
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    pub async fn fetch_pool_updates_in_range(
        &self,
        pool_address: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
        whitelist: Option<Vec<Address>>,
        blacklist: Option<Vec<Address>>,
    ) -> Result<Vec<PoolUpdate<ConcentratedPoolUpdatePayload>>, FetchPoolUpdatesInRangeError> {
        if to <= from {
            return Err(FetchPoolUpdatesInRangeError::InvalidRange(to, from));
        }

        let page_size = SUBGRAPH_PAGE_SIZE / 2;

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));
        let whitelist: Option<Vec<SerdeAddress>> =
            whitelist.map(|whitelist| whitelist.into_iter().map(SerdeAddress).collect());
        let blacklist: Option<Vec<SerdeAddress>> =
            blacklist.map(|blacklist| blacklist.into_iter().map(SerdeAddress).collect());

        let mut last_tick_update_id = Bytes::new();
        let mut last_liquidity_update_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let mut tick_updates_in_range = vec![];
            let mut liquidity_updates_in_range = vec![];

            if let Some(ref whitelist) = whitelist {
                let response = self
                    .client
                    .query(WhitelistedPoolEventsInRangeQuery::build(
                        WhitelistedPoolEventsInRangeVariables {
                            from,
                            to,
                            page_size,
                            pool: pool_address.encode_hex_with_prefix(),
                            last_liquidity_update_id: Some(last_liquidity_update_id.clone().into()),
                            last_tick_update_id: Some(last_tick_update_id.clone().into()),
                            whitelist: Some(whitelist.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchPoolUpdatesInRangeError::Query)?;
                tick_updates_in_range.extend(response.tick_moving_swaps.into_iter());
                liquidity_updates_in_range.extend(response.liquidity_changes.into_iter());
            } else if let Some(ref blacklist) = blacklist {
                let response = self
                    .client
                    .query(BlacklistedPoolEventsInRangeQuery::build(
                        BlacklistedPoolEventsInRangeVariables {
                            from,
                            to,
                            page_size,
                            pool: pool_address.encode_hex_with_prefix(),
                            last_liquidity_update_id: Some(last_liquidity_update_id.clone().into()),
                            last_tick_update_id: Some(last_tick_update_id.clone().into()),
                            blacklist: Some(blacklist.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchPoolUpdatesInRangeError::Query)?;
                tick_updates_in_range.extend(response.tick_moving_swaps.into_iter());
                liquidity_updates_in_range.extend(response.liquidity_changes.into_iter());
            } else {
                let response = self
                    .client
                    .query(UnrestrictedPoolEventsInRangeQuery::build(
                        UnrestrictedPoolEventsInRangeVariables {
                            from,
                            to,
                            page_size,
                            pool: pool_address.encode_hex_with_prefix(),
                            last_liquidity_update_id: Some(last_liquidity_update_id.clone().into()),
                            last_tick_update_id: Some(last_tick_update_id.clone().into()),
                        },
                    ))
                    .await
                    .map_err(FetchPoolUpdatesInRangeError::Query)?;
                tick_updates_in_range.extend(response.tick_moving_swaps.into_iter());
                liquidity_updates_in_range.extend(response.liquidity_changes.into_iter());
            };

            if let Some(last) = tick_updates_in_range.last() {
                last_tick_update_id = last.id.0.clone();
            }
            if let Some(last) = liquidity_updates_in_range.last() {
                last_liquidity_update_id = last.id.0.clone();
            }

            let should_break = tick_updates_in_range.len() < page_size as usize
                && liquidity_updates_in_range.len() < page_size as usize;

            for tick_update in tick_updates_in_range.into_iter() {
                updates.push(SortablePoolUpdate {
                    id: tick_update.id.0,
                    timestamp: u256_to_naive_date_time(tick_update.transaction.block.timestamp.0)
                        .map_err(FetchPoolUpdatesInRangeError::ConvertTimestamp)?,
                    payload: ConcentratedPoolUpdatePayload::Tick(tick_update.new_tick.0),
                });
            }

            for liquidity_update in liquidity_updates_in_range.into_iter() {
                let timestamp: NaiveDateTime =
                    u256_to_naive_date_time(liquidity_update.transaction.block.timestamp.0)
                        .map_err(FetchPoolUpdatesInRangeError::ConvertTimestamp)?;

                if !liquidity_update.position.direct {
                    updates.push(SortablePoolUpdate {
                        id: liquidity_update.id.0,
                        timestamp,
                        payload: ConcentratedPoolUpdatePayload::Position {
                            id: liquidity_update.position.id.0,
                            owner: liquidity_update.position.owner.0,
                            lower_tick: liquidity_update.position.lower_tick.0,
                            upper_tick: liquidity_update.position.upper_tick.0,
                            direct: false,
                            delta: liquidity_update.delta.0,
                        },
                    });
                }
            }

            if should_break {
                break;
            }
        }

        updates.sort_by_key(|update| update.id.clone());

        Ok(updates
            .into_iter()
            .map(|update| PoolUpdate {
                timestamp: update.timestamp,
                payload: update.payload,
            })
            .collect())
    }
}

#[cfg(test)]
mod test {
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
                                "transaction": {
                                    "block": {
                                        "timestamp": "1728016367"
                                    }
                                },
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
                                "transaction": {
                                    "block": {
                                        "timestamp": "1728016367"
                                    }
                                },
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
                        "tickMovingSwaps": [
                            {
                                "id": "0x02",
                                "transaction": {
                                    "block": {
                                        "timestamp": "1728016367"
                                    }
                                },
                                "newTick": "276224"
                            },
                            {
                                "id": "0x08",
                                "transaction": {
                                    "block": {
                                        "timestamp": "1728016367"
                                    }
                                },
                                "newTick": "73263"
                            }
                        ]
                    }
                }
            )))
            .up_to_n_times(1)
            .mount(&mock_server)
            .await;

        let updates = ConcentratedLiquidityAmmSubgraphClient::new(
            "foo".into(),
            Amm::ConcentratedLiquidityV3,
            mock_server.uri(),
        )
        .unwrap()
        .fetch_pool_updates_in_range(
            Address::ZERO,
            Utc::now().naive_utc(),
            Utc::now().naive_utc(),
            None,
            None,
        )
        .await
        .unwrap();

        assert_eq!(updates.len(), 4);

        let mut updates = updates.into_iter();
        assert!(matches!(
            updates.next().unwrap().payload,
            ConcentratedPoolUpdatePayload::Position { id, owner: _, lower_tick: _, upper_tick: _, direct: _, delta: _ } if id == "0x01".parse::<Bytes>().unwrap()
        ));
        assert!(matches!(
            updates.next().unwrap().payload,
            ConcentratedPoolUpdatePayload::Tick(new_tick) if new_tick == I256::from_dec_str("276224").unwrap()
        ));
        assert!(matches!(
            updates.next().unwrap().payload,
            ConcentratedPoolUpdatePayload::Position { id, owner: _, lower_tick: _, upper_tick: _, direct: _, delta: _ } if id == "0x02".parse::<Bytes>().unwrap()
        ));
        assert!(matches!(
            updates.next().unwrap().payload,
            ConcentratedPoolUpdatePayload::Tick(new_tick) if new_tick == I256::from_dec_str("73263").unwrap()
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
        let operation = UnrestrictedInitialCampaignPositionsQuery::build(
            UnrestrictedInitialCampaignPositionsVariables {
                pool: "0x0000000000000000000000000000000000000001".into(),
                block: 123,
                page_size: 10,
                last_id: Some(SerdeBytes(
                    "0x0000000000000000000000000000000000000000000000000000000000000000"
                        .parse::<Bytes>()
                        .unwrap(),
                )),
                liquidity_gt: Some(U256::ZERO.into()),
            },
        );
        assert_eq!(
            operation.query,
            "query UnrestrictedInitialCampaignPositionsQuery($block: Int!, $pageSize: Int!, $pool: String!, $liquidityGt: BigInt, $lastId: Bytes) {\n  positions(block: {number: $block}, first: $pageSize, where: {pool: $pool, id_gt: $lastId, liquidity_gt: $liquidityGt, direct: false}) {\n    id\n    owner\n    lowerTick\n    upperTick\n    liquidity\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"block\":123,\"pageSize\":10,\"pool\":\"0x0000000000000000000000000000000000000001\",\"liquidityGt\":\"0\",\"lastId\":\"0x0000000000000000000000000000000000000000000000000000000000000000\"}"
        );

        let operation = WhitelistedInitialCampaignPositionsQuery::build(
            WhitelistedInitialCampaignPositionsVariables {
                pool: "0x0000000000000000000000000000000000000001".into(),
                block: 123,
                page_size: 10,
                last_id: Some(SerdeBytes(
                    "0x0000000000000000000000000000000000000000000000000000000000000000"
                        .parse::<Bytes>()
                        .unwrap(),
                )),
                liquidity_gt: Some(U256::ZERO.into()),
                whitelist: Some(vec![SerdeAddress(
                    "0x0000000000000000000000000000000000000002"
                        .parse::<Address>()
                        .unwrap(),
                )]),
            },
        );
        assert_eq!(
            operation.query,
            "query WhitelistedInitialCampaignPositionsQuery($block: Int!, $pageSize: Int!, $pool: String!, $lastId: Bytes, $liquidityGt: BigInt, $whitelist: [Bytes!]) {\n  positions(block: {number: $block}, first: $pageSize, where: {pool: $pool, id_gt: $lastId, liquidity_gt: $liquidityGt, direct: false, owner_in: $whitelist}) {\n    id\n    owner\n    lowerTick\n    upperTick\n    liquidity\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"block\":123,\"pageSize\":10,\"pool\":\"0x0000000000000000000000000000000000000001\",\"lastId\":\"0x0000000000000000000000000000000000000000000000000000000000000000\",\"liquidityGt\":\"0\",\"whitelist\":[\"0x0000000000000000000000000000000000000002\"]}"
        );

        let operation = BlacklistedInitialCampaignPositionsQuery::build(
            BlacklistedInitialCampaignPositionsVariables {
                pool: "0x0000000000000000000000000000000000000042".into(),
                block: 123,
                page_size: 10,
                last_id: Some(SerdeBytes(
                    "0x0000000000000000000000000000000000000000000000000000000000000000"
                        .parse::<Bytes>()
                        .unwrap(),
                )),
                liquidity_gt: Some(U256::ZERO.into()),
                blacklist: Some(vec![SerdeAddress(
                    "0x0000000000000000000000000000000000000003"
                        .parse::<Address>()
                        .unwrap(),
                )]),
            },
        );
        assert_eq!(
            operation.query,
            "query BlacklistedInitialCampaignPositionsQuery($block: Int!, $pageSize: Int!, $pool: String!, $lastId: Bytes, $liquidityGt: BigInt, $blacklist: [Bytes!]) {\n  positions(block: {number: $block}, first: $pageSize, where: {pool: $pool, id_gt: $lastId, liquidity_gt: $liquidityGt, direct: false, owner_not_in: $blacklist}) {\n    id\n    owner\n    lowerTick\n    upperTick\n    liquidity\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"block\":123,\"pageSize\":10,\"pool\":\"0x0000000000000000000000000000000000000042\",\"lastId\":\"0x0000000000000000000000000000000000000000000000000000000000000000\",\"liquidityGt\":\"0\",\"blacklist\":[\"0x0000000000000000000000000000000000000003\"]}"
        );
    }

    #[test]
    fn test_pool_updates_in_range_query() {
        let operation =
            UnrestrictedPoolEventsInRangeQuery::build(UnrestrictedPoolEventsInRangeVariables {
                pool: "0x0000000000000000000000000000000000000001".into(),
                from: Some(SerdeU256("123".parse::<U256>().unwrap())),
                to: Some(SerdeU256("125".parse::<U256>().unwrap())),
                page_size: 10,
                last_liquidity_update_id: Some(SerdeBytes(Bytes::new())),
                last_tick_update_id: Some(SerdeBytes(Bytes::new())),
            });
        assert_eq!(
            operation.query,
            "query UnrestrictedPoolEventsInRangeQuery($from: BigInt, $to: BigInt, $pageSize: Int!, $pool: String!, $lastLiquidityUpdateId: Bytes, $lastTickUpdateId: Bytes) {\n  liquidityChanges(first: $pageSize, where: {id_gt: $lastLiquidityUpdateId, position_: {pool: $pool}, transaction_: {block_: {timestamp_gt: $from, timestamp_lte: $to}}}) {\n    id\n    transaction {\n      block {\n        timestamp\n      }\n    }\n    delta\n    position {\n      id\n      owner\n      direct\n      lowerTick\n      upperTick\n    }\n  }\n  tickMovingSwaps(first: $pageSize, where: {id_gt: $lastTickUpdateId, pool: $pool, transaction_: {block_: {timestamp_gt: $from, timestamp_lte: $to}}}) {\n    id\n    transaction {\n      block {\n        timestamp\n      }\n    }\n    newTick\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"from\":\"123\",\"to\":\"125\",\"pageSize\":10,\"pool\":\"0x0000000000000000000000000000000000000001\",\"lastLiquidityUpdateId\":\"0x\",\"lastTickUpdateId\":\"0x\"}"
        );

        let operation =
            WhitelistedPoolEventsInRangeQuery::build(WhitelistedPoolEventsInRangeVariables {
                pool: "0x0000000000000000000000000000000000000002".into(),
                from: Some(SerdeU256("223".parse::<U256>().unwrap())),
                to: Some(SerdeU256("225".parse::<U256>().unwrap())),
                page_size: 12,
                last_liquidity_update_id: Some(SerdeBytes(
                    "0x0000000000000000000000000000000000000000000000000000000000000031"
                        .parse::<Bytes>()
                        .unwrap(),
                )),
                last_tick_update_id: Some(SerdeBytes(
                    "0x1200000000000000000000000000000000000000000000000000000000000031"
                        .parse::<Bytes>()
                        .unwrap(),
                )),
                whitelist: Some(vec![SerdeAddress(
                    "0x0000000000000000000000000000000000000091"
                        .parse::<Address>()
                        .unwrap(),
                )]),
            });
        assert_eq!(
            operation.query,
            "query WhitelistedPoolEventsInRangeQuery($from: BigInt, $to: BigInt, $pageSize: Int!, $pool: String!, $lastLiquidityUpdateId: Bytes, $lastTickUpdateId: Bytes, $whitelist: [Bytes!]) {\n  liquidityChanges(first: $pageSize, where: {id_gt: $lastLiquidityUpdateId, position_: {pool: $pool, owner_in: $whitelist}, transaction_: {block_: {timestamp_gt: $from, timestamp_lte: $to}}}) {\n    id\n    transaction {\n      block {\n        timestamp\n      }\n    }\n    delta\n    position {\n      id\n      owner\n      direct\n      lowerTick\n      upperTick\n    }\n  }\n  tickMovingSwaps(first: $pageSize, where: {id_gt: $lastTickUpdateId, pool: $pool, transaction_: {block_: {timestamp_gt: $from, timestamp_lte: $to}}}) {\n    id\n    transaction {\n      block {\n        timestamp\n      }\n    }\n    newTick\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"from\":\"223\",\"to\":\"225\",\"pageSize\":12,\"pool\":\"0x0000000000000000000000000000000000000002\",\"lastLiquidityUpdateId\":\"0x0000000000000000000000000000000000000000000000000000000000000031\",\"lastTickUpdateId\":\"0x1200000000000000000000000000000000000000000000000000000000000031\",\"whitelist\":[\"0x0000000000000000000000000000000000000091\"]}"
        );

        let operation =
            BlacklistedPoolEventsInRangeQuery::build(BlacklistedPoolEventsInRangeVariables {
                pool: "0x0000000000000000000000000000000000000003".into(),
                from: Some(SerdeU256("253".parse::<U256>().unwrap())),
                to: Some(SerdeU256("275".parse::<U256>().unwrap())),
                page_size: 17,
                last_liquidity_update_id: Some(SerdeBytes(
                    "0x0000000000000000000000000000000000000000000000000000000000000972"
                        .parse::<Bytes>()
                        .unwrap(),
                )),
                last_tick_update_id: Some(SerdeBytes(
                    "0x1251000000000000000000000000000000000000000000000000000000000031"
                        .parse::<Bytes>()
                        .unwrap(),
                )),
                blacklist: Some(vec![SerdeAddress(
                    "0x0000000000000000000000000000000000000191"
                        .parse::<Address>()
                        .unwrap(),
                )]),
            });
        assert_eq!(
            operation.query,
            "query BlacklistedPoolEventsInRangeQuery($from: BigInt, $to: BigInt, $pageSize: Int!, $pool: String!, $lastLiquidityUpdateId: Bytes, $lastTickUpdateId: Bytes, $blacklist: [Bytes!]) {\n  liquidityChanges(first: $pageSize, where: {id_gt: $lastLiquidityUpdateId, position_: {pool: $pool, owner_not_in: $blacklist}, transaction_: {block_: {timestamp_gt: $from, timestamp_lte: $to}}}) {\n    id\n    transaction {\n      block {\n        timestamp\n      }\n    }\n    delta\n    position {\n      id\n      owner\n      direct\n      lowerTick\n      upperTick\n    }\n  }\n  tickMovingSwaps(first: $pageSize, where: {id_gt: $lastTickUpdateId, pool: $pool, transaction_: {block_: {timestamp_gt: $from, timestamp_lte: $to}}}) {\n    id\n    transaction {\n      block {\n        timestamp\n      }\n    }\n    newTick\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"from\":\"253\",\"to\":\"275\",\"pageSize\":17,\"pool\":\"0x0000000000000000000000000000000000000003\",\"lastLiquidityUpdateId\":\"0x0000000000000000000000000000000000000000000000000000000000000972\",\"lastTickUpdateId\":\"0x1251000000000000000000000000000000000000000000000000000000000031\",\"blacklist\":[\"0x0000000000000000000000000000000000000191\"]}"
        );
    }
}
