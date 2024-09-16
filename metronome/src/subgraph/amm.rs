use alloy::hex::ToHexExt;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError, SubgraphQueryError},
    traits::ToPrimitive,
    types::{
        raw_specification::RawSpecification, Address, BigInt, BigUint, Bytes, Campaign, LightBlock,
        NaiveDateTimeFromBigUintError, Position,
    },
};
use thiserror::Error;

use crate::{
    db::GetPoolTokenPricesInRange,
    types::{PoolUpdate, PoolUpdatePayload, PositionUpdate, TickUpdate},
};

use super::{
    amm_subgraph_schema as schema, SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT,
};

// pool by id query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Pool")]
struct PoolById {
    #[allow(unused)]
    id: Bytes,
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
    tick: BigInt,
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
    id: Bytes,
    owner: Address,
    lower_tick: BigInt,
    upper_tick: BigInt,
    liquidity: BigUint,
}

#[derive(QueryVariables, Debug)]
struct UnrestrictedInitialCampaignPositionsVariables {
    block: i32,
    page_size: i32,
    pool: String,
    liquidity_gt: Option<BigUint>,
    last_id: Option<Bytes>,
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
    last_id: Option<Bytes>,
    liquidity_gt: Option<BigUint>,
    whitelist: Option<Vec<Address>>,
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
    last_id: Option<Bytes>,
    liquidity_gt: Option<BigUint>,
    blacklist: Option<Vec<Address>>,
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
    timestamp: BigUint,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Position")]
struct PoolEventPosition {
    id: Bytes,
    owner: Address,
    lower_tick: BigInt,
    upper_tick: BigInt,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "amm-subgraph", graphql_type = "Event")]
struct PoolEventInRange {
    id: Bytes,
    block: PoolEventBlock,
    liquidity_delta: Option<BigInt>,
    position: Option<PoolEventPosition>,
    new_tick: Option<BigInt>,
}

#[derive(QueryVariables, Debug)]
struct UnrestrictedPoolEventsInRangeVariables {
    from: Option<BigUint>,
    to: Option<BigUint>,
    page_size: i32,
    pool: String,
    last_id: Option<Bytes>,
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
            // FIXME: for now direct positions are ignored, address this once direct
            // positions are supported
            position_: { direct: false },
        }
    )]
    events: Vec<PoolEventInRange>,
}

// whitelisted pool updates in range query struct

#[derive(QueryVariables, Debug)]
struct WhitelistedPoolEventsInRangeVariables {
    from: Option<BigUint>,
    to: Option<BigUint>,
    page_size: i32,
    pool: String,
    last_id: Option<Bytes>,
    whitelist: Option<Vec<Address>>,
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
            position_: {
                owner_in: $whitelist,
                // FIXME: for now direct positions are ignored, address this once direct
                // positions are supported
                direct: false
            }
        }
    )]
    events: Vec<PoolEventInRange>,
}

// blacklisted pool updates in range query struct

#[derive(QueryVariables, Debug)]
struct BlacklistedPoolEventsInRangeVariables {
    from: Option<BigUint>,
    to: Option<BigUint>,
    page_size: i32,
    pool: String,
    last_id: Option<Bytes>,
    blacklist: Option<Vec<Address>>,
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
            position_: {
                owner_not_in: $blacklist,
                // FIXME: for now direct positions are ignored, address this once direct
                // positions are supported
                direct: false
            }
        }
    )]
    events: Vec<PoolEventInRange>,
}

// errors

#[derive(Error, Debug)]
pub enum FetchPoolTickAtBlockError {
    #[error("Could not convert block number {0} to i32")]
    ConvertBlockNumber(BigUint),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("No pool with id {0} found")]
    NoPool(String),
}

#[derive(Error, Debug)]
pub enum FetchInitialCampaignPositionsError {
    #[error("Could not convert block number {0} to i32")]
    ConvertBlockNumber(BigUint),
    #[error("Could not get pool token prices from {0} to {1} from the database")]
    GetPoolTokenPricesInRange(
        NaiveDateTime,
        NaiveDateTime,
        #[source] GetPoolTokenPricesInRange,
    ),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("Missing token price")]
    NoTokenPrice,
}

#[derive(Error, Debug)]
pub enum FetchPoolUpdatesInRangeError {
    #[error("Invalid time range given: to comes before from")]
    InvalidRange,
    #[error("Could not get pool token prices from {0} to {1} from the database")]
    GetPoolTokenPricesInRange(
        NaiveDateTime,
        NaiveDateTime,
        #[source] GetPoolTokenPricesInRange,
    ),
    #[error("An error occurred when executing the subgraph query")]
    Query(#[source] SubgraphQueryError),
    #[error("Error while converting update timestamp to date")]
    ConvertTimestamp(#[source] NaiveDateTimeFromBigUintError),
    #[error("Missing token price")]
    NoTokenPrice,
    #[error("Uknown pool update encountered")]
    UnknownUpdate,
}

pub struct AmmSubgraphClient {
    chain_id: BigUint,
    inner: SubgraphClient,
}

#[cfg_attr(test, mockall::automock)]
impl AmmSubgraphClient {
    pub fn new<U: reqwest::IntoUrl + 'static>(
        chain_id: BigUint,
        url: U,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            chain_id,
            inner: SubgraphClient::new(url, SUBGRAPH_TIMEOUT, SUBGRAPH_MAX_RPS)?,
        })
    }

    pub async fn fetch_owns_pool(&self, pool: &Address) -> Result<bool, SubgraphQueryError> {
        Ok(self
            .inner
            .query(PoolByIdQuery::build(PoolByIdVariables {
                pool: pool.encode_hex_with_prefix().into(),
            }))
            .await?
            .pool
            .is_some())
    }

    pub async fn fetch_pool_tick_at_block(
        &self,
        pool: &Address,
        block_number: &BigUint,
    ) -> Result<BigInt, FetchPoolTickAtBlockError> {
        let block = block_number
            .to_i32()
            .ok_or(FetchPoolTickAtBlockError::ConvertBlockNumber(
                block_number.clone(),
            ))?;
        let pool = pool.encode_hex_with_prefix();

        Ok(self
            .inner
            .query(PoolTickAtBlockQuery::build(PoolTickAtBlockVariables {
                block,
                pool: pool.clone().into(),
            }))
            .await
            .map_err(FetchPoolTickAtBlockError::Query)?
            .pool
            .ok_or(FetchPoolTickAtBlockError::NoPool(pool))?
            .tick)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn fetch_initial_campaign_positions<'a>(
        &self,
        campaign: &Campaign,
        block: &LightBlock,
        specification: Option<&'a RawSpecification>,
    ) -> Result<Vec<Position>, FetchInitialCampaignPositionsError> {
        let block_number =
            block
                .number
                .to_i32()
                .ok_or(FetchInitialCampaignPositionsError::ConvertBlockNumber(
                    block.number.clone(),
                ))?;
        let pool = campaign.pool_address;
        let mut last_id = Bytes::empty();

        let mut positions = vec![];
        loop {
            let initial_positions = if let Some(whitelist) =
                specification.and_then(|specification| specification.whitelist.as_ref())
            {
                self.inner
                    .query(WhitelistedInitialCampaignPositionsQuery::build(
                        WhitelistedInitialCampaignPositionsVariables {
                            block: block_number,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            pool: pool.encode_hex_with_prefix(),
                            last_id: Some(last_id),
                            liquidity_gt: Some(BigUint::zero()),
                            whitelist: Some(whitelist.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchInitialCampaignPositionsError::Query)?
                    .positions
            } else if let Some(blacklist) =
                specification.and_then(|specification| specification.blacklist.as_ref())
            {
                self.inner
                    .query(BlacklistedInitialCampaignPositionsQuery::build(
                        BlacklistedInitialCampaignPositionsVariables {
                            block: block_number,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            pool: pool.encode_hex_with_prefix(),
                            last_id: Some(last_id),
                            liquidity_gt: Some(BigUint::zero()),
                            blacklist: Some(blacklist.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchInitialCampaignPositionsError::Query)?
                    .positions
            } else {
                self.inner
                    .query(UnrestrictedInitialCampaignPositionsQuery::build(
                        UnrestrictedInitialCampaignPositionsVariables {
                            block: block_number,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            pool: pool.encode_hex_with_prefix(),
                            last_id: Some(last_id),
                            liquidity_gt: Some(BigUint::zero()),
                        },
                    ))
                    .await
                    .map_err(FetchInitialCampaignPositionsError::Query)?
                    .positions
            };

            last_id = if initial_positions.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::empty()
            } else {
                initial_positions.last().unwrap().id.clone()
            };

            for initial_position in initial_positions.into_iter() {
                positions.push(Position {
                    chain_id: self.chain_id.clone(),
                    campaign_id: campaign.id,
                    id: initial_position.id,
                    owner: initial_position.owner,
                    direct: false,
                    lower_tick: initial_position.lower_tick,
                    upper_tick: initial_position.upper_tick,
                    liquidity: initial_position.liquidity,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn fetch_pool_updates_in_range<'a>(
        &self,
        pool: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
        specification: Option<&'a RawSpecification>,
    ) -> Result<Vec<PoolUpdate>, FetchPoolUpdatesInRangeError> {
        if to <= from {
            return Err(FetchPoolUpdatesInRangeError::InvalidRange);
        }

        let pool = pool.encode_hex_with_prefix();
        let from = Some(from.and_utc().timestamp().into());
        let to = Some(to.and_utc().timestamp().into());
        let mut last_id = Bytes::empty();

        let mut updates = vec![];
        loop {
            let updates_in_range = if let Some(whitelist) =
                specification.and_then(|specification| specification.whitelist.as_ref())
            {
                self.inner
                    .query(WhitelistedPoolEventsInRangeQuery::build(
                        WhitelistedPoolEventsInRangeVariables {
                            from: from.clone(),
                            to: to.clone(),
                            page_size: SUBGRAPH_PAGE_SIZE,
                            pool: pool.clone(),
                            last_id: Some(last_id),
                            whitelist: Some(whitelist.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchPoolUpdatesInRangeError::Query)?
                    .events
            } else if let Some(blacklist) =
                specification.and_then(|specification| specification.blacklist.as_ref())
            {
                self.inner
                    .query(BlacklistedPoolEventsInRangeQuery::build(
                        BlacklistedPoolEventsInRangeVariables {
                            from: from.clone(),
                            to: to.clone(),
                            page_size: SUBGRAPH_PAGE_SIZE,
                            pool: pool.clone(),
                            last_id: Some(last_id),
                            blacklist: Some(blacklist.clone()),
                        },
                    ))
                    .await
                    .map_err(FetchPoolUpdatesInRangeError::Query)?
                    .events
            } else {
                self.inner
                    .query(UnrestrictedPoolEventsInRangeQuery::build(
                        UnrestrictedPoolEventsInRangeVariables {
                            from: from.clone(),
                            to: to.clone(),
                            page_size: SUBGRAPH_PAGE_SIZE,
                            pool: pool.clone(),
                            last_id: Some(last_id),
                        },
                    ))
                    .await
                    .map_err(FetchPoolUpdatesInRangeError::Query)?
                    .events
            };

            last_id = if updates_in_range.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::empty()
            } else {
                updates_in_range.last().unwrap().id.clone()
            };

            for update_in_range in updates_in_range.into_iter() {
                let timestamp: NaiveDateTime = update_in_range
                    .block
                    .timestamp
                    .try_into()
                    .map_err(FetchPoolUpdatesInRangeError::ConvertTimestamp)?;

                if let Some(new_tick) = update_in_range.new_tick {
                    updates.push(PoolUpdate {
                        timestamp,
                        payload: PoolUpdatePayload::Tick(TickUpdate { new_tick }),
                    });
                } else if let (Some(liquidity_delta), Some(updated_position)) =
                    (update_in_range.liquidity_delta, update_in_range.position)
                {
                    updates.push(PoolUpdate {
                        timestamp,
                        payload: PoolUpdatePayload::Position(PositionUpdate {
                            id: updated_position.id,
                            owner: updated_position.owner,
                            lower_tick: updated_position.lower_tick,
                            upper_tick: updated_position.upper_tick,
                            direct: false,
                            delta: liquidity_delta,
                        }),
                    });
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
                last_id: Some(
                    "0x0000000000000000000000000000000000000000000000000000000000000000"
                        .parse::<Bytes>()
                        .unwrap(),
                ),
                liquidity_gt: Some(BigUint::zero()),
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
                last_id: Some(
                    "0x0000000000000000000000000000000000000000000000000000000000000000"
                        .parse::<Bytes>()
                        .unwrap(),
                ),
                liquidity_gt: Some(BigUint::zero()),
                whitelist: Some(vec!["0x0000000000000000000000000000000000000002"
                    .parse::<Address>()
                    .unwrap()]),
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
                last_id: Some(
                    "0x0000000000000000000000000000000000000000000000000000000000000000"
                        .parse::<Bytes>()
                        .unwrap(),
                ),
                liquidity_gt: Some(BigUint::zero()),
                blacklist: Some(vec!["0x0000000000000000000000000000000000000003"
                    .parse::<Address>()
                    .unwrap()]),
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
                from: Some("123".parse::<BigUint>().unwrap()),
                to: Some("125".parse::<BigUint>().unwrap()),
                page_size: 10,
                last_id: Some(
                    "0x0000000000000000000000000000000000000000000000000000000000000000"
                        .parse::<Bytes>()
                        .unwrap(),
                ),
            });
        assert_eq!(
            operation.query,
            "query UnrestrictedPoolEventsInRangeQuery($from: BigInt, $to: BigInt, $pageSize: Int!, $pool: String!, $lastId: Bytes) {\n  events(first: $pageSize, orderBy: id, orderDirection: asc, where: {id_gt: $lastId, pool: $pool, block_: {timestamp_gt: $from, timestamp_lte: $to}, position_: {direct: false}}) {\n    id\n    block {\n      timestamp\n    }\n    liquidityDelta\n    position {\n      id\n      owner\n      lowerTick\n      upperTick\n    }\n    newTick\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"from\":\"123\",\"to\":\"125\",\"pageSize\":10,\"pool\":\"0x0000000000000000000000000000000000000001\",\"lastId\":\"0x0000000000000000000000000000000000000000000000000000000000000000\"}"
        );

        let operation =
            WhitelistedPoolEventsInRangeQuery::build(WhitelistedPoolEventsInRangeVariables {
                pool: "0x0000000000000000000000000000000000000002".into(),
                from: Some("223".parse::<BigUint>().unwrap()),
                to: Some("225".parse::<BigUint>().unwrap()),
                page_size: 12,
                last_id: Some(
                    "0x0000000000000000000000000000000000000000000000000000000000000031"
                        .parse::<Bytes>()
                        .unwrap(),
                ),
                whitelist: Some(vec!["0x0000000000000000000000000000000000000091"
                    .parse::<Address>()
                    .unwrap()]),
            });
        assert_eq!(
            operation.query,
            "query WhitelistedPoolEventsInRangeQuery($from: BigInt, $to: BigInt, $pageSize: Int!, $pool: String!, $lastId: Bytes, $whitelist: [Bytes!]) {\n  events(first: $pageSize, orderBy: id, orderDirection: asc, where: {id_gt: $lastId, pool: $pool, block_: {timestamp_gt: $from, timestamp_lte: $to}, position_: {owner_in: $whitelist, direct: false}}) {\n    id\n    block {\n      timestamp\n    }\n    liquidityDelta\n    position {\n      id\n      owner\n      lowerTick\n      upperTick\n    }\n    newTick\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"from\":\"223\",\"to\":\"225\",\"pageSize\":12,\"pool\":\"0x0000000000000000000000000000000000000002\",\"lastId\":\"0x0000000000000000000000000000000000000000000000000000000000000031\",\"whitelist\":[\"0x0000000000000000000000000000000000000091\"]}"
        );

        let operation =
            BlacklistedPoolEventsInRangeQuery::build(BlacklistedPoolEventsInRangeVariables {
                pool: "0x0000000000000000000000000000000000000003".into(),
                from: Some("253".parse::<BigUint>().unwrap()),
                to: Some("275".parse::<BigUint>().unwrap()),
                page_size: 17,
                last_id: Some(
                    "0x0000000000000000000000000000000000000000000000000000000000000071"
                        .parse::<Bytes>()
                        .unwrap(),
                ),
                blacklist: Some(vec!["0x0000000000000000000000000000000000000191"
                    .parse::<Address>()
                    .unwrap()]),
            });
        assert_eq!(
            operation.query,
            "query BlacklistedPoolEventsInRangeQuery($from: BigInt, $to: BigInt, $pageSize: Int!, $pool: String!, $lastId: Bytes, $blacklist: [Bytes!]) {\n  events(first: $pageSize, orderBy: id, orderDirection: asc, where: {id_gt: $lastId, pool: $pool, block_: {timestamp_gt: $from, timestamp_lte: $to}, position_: {owner_not_in: $blacklist, direct: false}}) {\n    id\n    block {\n      timestamp\n    }\n    liquidityDelta\n    position {\n      id\n      owner\n      lowerTick\n      upperTick\n    }\n    newTick\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"from\":\"253\",\"to\":\"275\",\"pageSize\":17,\"pool\":\"0x0000000000000000000000000000000000000003\",\"lastId\":\"0x0000000000000000000000000000000000000000000000000000000000000071\",\"blacklist\":[\"0x0000000000000000000000000000000000000191\"]}"
        );
    }
}
