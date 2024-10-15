use alloy::{
    hex::ToHexExt,
    primitives::{Address, Bytes, I256, U256},
};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    subgraphs::{amm_subgraph_schema as schema, SerdeAddress, SerdeBytes, SerdeI256, SerdeU256},
    utils::{naive_date_time_to_u256, u256_to_naive_date_time, NaiveDateTimeFromU256Error},
};
use thiserror::Error;

use crate::{
    db::campaigns::Position,
    types::misc::{PoolUpdate, PoolUpdatePayload, PositionUpdate, TickUpdate},
};

use super::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

// pool by id query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Pool")]
struct PoolById {
    #[allow(unused)]
    id: SerdeBytes,
}

#[derive(QueryVariables, Debug)]
struct PoolByIdVariables {
    pool: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "amm-subgraph",
    graphql_type = "Query",
    variables = "PoolByIdVariables"
)]
struct PoolByIdQuery {
    #[arguments(id: $pool)]
    pool: Option<PoolById>,
}

// pool tick at block query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Pool")]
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
    schema = "amm-subgraph",
    graphql_type = "Query",
    variables = "PoolTickAtBlockVariables"
)]
struct PoolTickAtBlockQuery {
    #[arguments(id: $pool, block: { number: $block })]
    pool: Option<PoolTickAtBlock>,
}

// initial campaign positions unrestricted query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Position")]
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
    schema = "amm-subgraph",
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
    schema = "amm-subgraph",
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
    schema = "amm-subgraph",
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
#[cynic(schema = "amm-subgraph", graphql_type = "Block")]
struct PoolEventBlock {
    timestamp: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Position")]
struct PoolEventPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    direct: bool,
    lower_tick: SerdeI256,
    upper_tick: SerdeI256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Event")]
struct PoolEventInRange {
    id: SerdeBytes,
    block: PoolEventBlock,
    liquidity_delta: Option<SerdeI256>,
    position: Option<PoolEventPosition>,
    new_tick: Option<SerdeI256>,
}

#[derive(QueryVariables, Debug)]
struct UnrestrictedPoolEventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "amm-subgraph",
    graphql_type = "Query",
    variables = "UnrestrictedPoolEventsInRangeVariables"
)]
struct UnrestrictedPoolEventsInRangeQuery {
    #[arguments(
        first: $page_size,
        orderBy: id,
        orderDirection: asc,
        where: {
            id_gt: $last_id,
            pool: $pool,
            block_: { timestamp_gt: $from, timestamp_lte: $to },
        }
    )]
    events: Vec<PoolEventInRange>,
}

// whitelisted pool updates in range query struct

#[derive(QueryVariables, Debug)]
struct WhitelistedPoolEventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_id: Option<SerdeBytes>,
    whitelist: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "amm-subgraph",
    graphql_type = "Query",
    variables = "WhitelistedPoolEventsInRangeVariables"
)]
struct WhitelistedPoolEventsInRangeQuery {
    #[arguments(
        first: $page_size,
        orderBy: id,
        orderDirection: asc,
        where: {
            id_gt: $last_id,
            pool: $pool,
            block_: { timestamp_gt: $from, timestamp_lte: $to },
            position_: { owner_in: $whitelist }
        }
    )]
    events: Vec<PoolEventInRange>,
}

// blacklisted pool updates in range query struct

#[derive(QueryVariables, Debug)]
struct BlacklistedPoolEventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_id: Option<SerdeBytes>,
    blacklist: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "amm-subgraph",
    graphql_type = "Query",
    variables = "BlacklistedPoolEventsInRangeVariables"
)]
struct BlacklistedPoolEventsInRangeQuery {
    #[arguments(
        first: $page_size,
        orderBy: id,
        orderDirection: asc,
        where: {
            id_gt: $last_id,
            pool: $pool,
            block_: { timestamp_gt: $from, timestamp_lte: $to },
            position_: { owner_not_in: $blacklist }
        }
    )]
    events: Vec<PoolEventInRange>,
}

// errors

#[derive(Error, Debug)]
pub enum FetchPoolTickAtBlockError {
    #[error("Could not convert block number {0} to i32")]
    ConvertBlockNumber(U256),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("No pool with id {0} found")]
    NoPool(String),
}

#[derive(Error, Debug)]
pub enum FetchInitialCampaignPositionsError {
    #[error("Could not convert block number {0} to i32")]
    ConvertBlockNumber(U256),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
}

#[derive(Error, Debug)]
pub enum FetchPoolUpdatesInRangeError {
    #[error("Invalid time range given: {0} comes before or is the same as {1}")]
    InvalidRange(NaiveDateTime, NaiveDateTime),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("Error while converting update timestamp to date")]
    ConvertTimestamp(#[source] NaiveDateTimeFromU256Error),
    #[error("Uknown pool update encountered")]
    UnknownUpdate,
}

pub struct AmmSubgraphClient(SubgraphClient);

#[cfg_attr(test, mockall::automock)]
impl AmmSubgraphClient {
    pub fn new<U: reqwest::IntoUrl + 'static>(url: U) -> Result<Self, SubgraphClientError> {
        Ok(Self(SubgraphClient::new(
            url,
            SUBGRAPH_TIMEOUT,
            SUBGRAPH_MAX_RPS,
        )?))
    }

    pub async fn fetch_owns_pool(&self, pool: &Address) -> Result<bool, SubgraphQueryError> {
        Ok(self
            .0
            .query(PoolByIdQuery::build(PoolByIdVariables {
                pool: pool.encode_hex_with_prefix().into(),
            }))
            .await?
            .pool
            .is_some())
    }

    pub async fn fetch_pool_tick_at_block(
        &self,
        pool: Address,
        block_number: i64,
    ) -> Result<I256, FetchPoolTickAtBlockError> {
        let pool = pool.encode_hex_with_prefix();

        Ok(self
            .0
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
                .into_iter()
                .map(|address| SerdeAddress(*address))
                .collect()
        });
        let blacklist: Option<Vec<SerdeAddress>> = blacklist.map(|blacklist| {
            blacklist
                .into_iter()
                .map(|address| SerdeAddress(*address))
                .collect()
        });

        let mut positions = vec![];
        loop {
            let initial_positions = if let Some(ref whitelist) = whitelist {
                self.0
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
                self.0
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
                self.0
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
                    direct: false,
                    lower_tick: initial_position.lower_tick.0,
                    upper_tick: initial_position.upper_tick.0,
                    liquidity: initial_position.liquidity.0,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn fetch_pool_updates_in_range(
        &self,
        pool_address: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
        whitelist: Option<Vec<Address>>,
        blacklist: Option<Vec<Address>>,
    ) -> Result<Vec<PoolUpdate>, FetchPoolUpdatesInRangeError> {
        if to <= from {
            return Err(FetchPoolUpdatesInRangeError::InvalidRange(to, from));
        }

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));
        let whitelist: Option<Vec<SerdeAddress>> =
            whitelist.map(|whitelist| whitelist.into_iter().map(SerdeAddress).collect());
        let blacklist: Option<Vec<SerdeAddress>> =
            blacklist.map(|blacklist| blacklist.into_iter().map(SerdeAddress).collect());

        let mut last_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let updates_in_range = if let Some(ref whitelist) = whitelist {
                self.0
                    .query(WhitelistedPoolEventsInRangeQuery::build(
                        WhitelistedPoolEventsInRangeVariables {
                            from,
                            to,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            pool: pool_address.encode_hex_with_prefix(),
                            last_id: Some(last_id.into()),
                            whitelist: Some(whitelist.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchPoolUpdatesInRangeError::Query)?
                    .events
            } else if let Some(ref blacklist) = blacklist {
                self.0
                    .query(BlacklistedPoolEventsInRangeQuery::build(
                        BlacklistedPoolEventsInRangeVariables {
                            from,
                            to,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            pool: pool_address.encode_hex_with_prefix(),
                            last_id: Some(last_id.into()),
                            blacklist: Some(blacklist.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchPoolUpdatesInRangeError::Query)?
                    .events
            } else {
                self.0
                    .query(UnrestrictedPoolEventsInRangeQuery::build(
                        UnrestrictedPoolEventsInRangeVariables {
                            from,
                            to,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            pool: pool_address.encode_hex_with_prefix(),
                            last_id: Some(last_id.into()),
                        },
                    ))
                    .await
                    .map_err(FetchPoolUpdatesInRangeError::Query)?
                    .events
            };

            last_id = if updates_in_range.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                updates_in_range.last().unwrap().id.0.clone()
            };

            for update_in_range in updates_in_range.into_iter() {
                let timestamp: NaiveDateTime =
                    u256_to_naive_date_time(update_in_range.block.timestamp.0)
                        .map_err(FetchPoolUpdatesInRangeError::ConvertTimestamp)?;

                if let Some(new_tick) = update_in_range.new_tick {
                    updates.push(PoolUpdate {
                        timestamp,
                        payload: PoolUpdatePayload::Tick(TickUpdate {
                            new_tick: new_tick.0,
                        }),
                    });
                } else if let (Some(liquidity_delta), Some(updated_position)) =
                    (update_in_range.liquidity_delta, update_in_range.position)
                {
                    // FIXME: for now direct positions are ignored, address this once direct
                    // positions are supported
                    if !updated_position.direct {
                        updates.push(PoolUpdate {
                            timestamp,
                            payload: PoolUpdatePayload::Position(PositionUpdate {
                                id: updated_position.id.0,
                                owner: updated_position.owner.0,
                                lower_tick: updated_position.lower_tick.0,
                                upper_tick: updated_position.upper_tick.0,
                                direct: false,
                                delta: liquidity_delta.0,
                            }),
                        });
                    }
                } else {
                    Err(FetchPoolUpdatesInRangeError::UnknownUpdate)?;
                }
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(updates)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_pool_by_id_query() {
        let operation = PoolByIdQuery::build(PoolByIdVariables {
            pool: "0x0000000000000000000000000000000000000001".into(),
        });
        assert_eq!(
            operation.query,
            "query PoolByIdQuery($pool: ID!) {\n  pool(id: $pool) {\n    id\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"pool\":\"0x0000000000000000000000000000000000000001\"}"
        );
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
                last_id: Some(SerdeBytes(
                    "0x0000000000000000000000000000000000000000000000000000000000000000"
                        .parse::<Bytes>()
                        .unwrap(),
                )),
            });
        assert_eq!(
            operation.query,
            "query UnrestrictedPoolEventsInRangeQuery($from: BigInt, $to: BigInt, $pageSize: Int!, $pool: String!, $lastId: Bytes) {\n  events(first: $pageSize, orderBy: id, orderDirection: asc, where: {id_gt: $lastId, pool: $pool, block_: {timestamp_gt: $from, timestamp_lte: $to}}) {\n    id\n    block {\n      timestamp\n    }\n    liquidityDelta\n    position {\n      id\n      owner\n      direct\n      lowerTick\n      upperTick\n    }\n    newTick\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"from\":\"123\",\"to\":\"125\",\"pageSize\":10,\"pool\":\"0x0000000000000000000000000000000000000001\",\"lastId\":\"0x0000000000000000000000000000000000000000000000000000000000000000\"}"
        );

        let operation =
            WhitelistedPoolEventsInRangeQuery::build(WhitelistedPoolEventsInRangeVariables {
                pool: "0x0000000000000000000000000000000000000002".into(),
                from: Some(SerdeU256("223".parse::<U256>().unwrap())),
                to: Some(SerdeU256("225".parse::<U256>().unwrap())),
                page_size: 12,
                last_id: Some(SerdeBytes(
                    "0x0000000000000000000000000000000000000000000000000000000000000031"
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
            "query WhitelistedPoolEventsInRangeQuery($from: BigInt, $to: BigInt, $pageSize: Int!, $pool: String!, $lastId: Bytes, $whitelist: [Bytes!]) {\n  events(first: $pageSize, orderBy: id, orderDirection: asc, where: {id_gt: $lastId, pool: $pool, block_: {timestamp_gt: $from, timestamp_lte: $to}, position_: {owner_in: $whitelist}}) {\n    id\n    block {\n      timestamp\n    }\n    liquidityDelta\n    position {\n      id\n      owner\n      direct\n      lowerTick\n      upperTick\n    }\n    newTick\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"from\":\"223\",\"to\":\"225\",\"pageSize\":12,\"pool\":\"0x0000000000000000000000000000000000000002\",\"lastId\":\"0x0000000000000000000000000000000000000000000000000000000000000031\",\"whitelist\":[\"0x0000000000000000000000000000000000000091\"]}"
        );

        let operation =
            BlacklistedPoolEventsInRangeQuery::build(BlacklistedPoolEventsInRangeVariables {
                pool: "0x0000000000000000000000000000000000000003".into(),
                from: Some(SerdeU256("253".parse::<U256>().unwrap())),
                to: Some(SerdeU256("275".parse::<U256>().unwrap())),
                page_size: 17,
                last_id: Some(SerdeBytes(
                    "0x0000000000000000000000000000000000000000000000000000000000000071"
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
            "query BlacklistedPoolEventsInRangeQuery($from: BigInt, $to: BigInt, $pageSize: Int!, $pool: String!, $lastId: Bytes, $blacklist: [Bytes!]) {\n  events(first: $pageSize, orderBy: id, orderDirection: asc, where: {id_gt: $lastId, pool: $pool, block_: {timestamp_gt: $from, timestamp_lte: $to}, position_: {owner_not_in: $blacklist}}) {\n    id\n    block {\n      timestamp\n    }\n    liquidityDelta\n    position {\n      id\n      owner\n      direct\n      lowerTick\n      upperTick\n    }\n    newTick\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"from\":\"253\",\"to\":\"275\",\"pageSize\":17,\"pool\":\"0x0000000000000000000000000000000000000003\",\"lastId\":\"0x0000000000000000000000000000000000000000000000000000000000000071\",\"blacklist\":[\"0x0000000000000000000000000000000000000191\"]}"
        );
    }
}
