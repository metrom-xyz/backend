use alloy::{
    hex::ToHexExt,
    primitives::{Address, Bytes, U256},
};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{
        full_range_liquidity_amm_subgraph_schema as schema, SerdeAddress, SerdeBytes, SerdeI256,
        SerdeU256,
    },
    types::amm::Amm,
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};

use crate::{
    db::campaigns::Position,
    subgraph::{FetchInitialCampaignPositionsError, FetchPoolUpdatesInRangeError},
    types::{FullRangePoolPositionUpdatePayload, PoolUpdate},
};

use super::super::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT};

// initial campaign positions unrestricted query struct

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "full-range-liquidity-amm-subgraph",
    graphql_type = "Position"
)]
struct InitialCampaignPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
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
    schema = "full-range-liquidity-amm-subgraph",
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
            liquidity_gt: $liquidity_gt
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
    schema = "full-range-liquidity-amm-subgraph",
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
    schema = "full-range-liquidity-amm-subgraph",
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
            owner_not_in: $blacklist
        }
    )]
    positions: Vec<InitialCampaignPosition>,
}

// unrestricted pool updates in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "full-range-liquidity-amm-subgraph", graphql_type = "Block")]
struct LiquidityChangeBlock {
    timestamp: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "full-range-liquidity-amm-subgraph",
    graphql_type = "Transaction"
)]
struct LiquidityChangeTransaction {
    block: LiquidityChangeBlock,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "full-range-liquidity-amm-subgraph",
    graphql_type = "Position"
)]
struct LiquidityChangePosition {
    id: SerdeBytes,
    owner: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "full-range-liquidity-amm-subgraph",
    graphql_type = "LiquidityChange"
)]
struct LiquidityChange {
    id: SerdeBytes,
    transaction: LiquidityChangeTransaction,
    delta: SerdeI256,
    position: LiquidityChangePosition,
}

#[derive(QueryVariables, Debug)]
struct UnrestrictedLiquidityChangesInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "full-range-liquidity-amm-subgraph",
    graphql_type = "Query",
    variables = "UnrestrictedLiquidityChangesInRangeVariables"
)]
struct UnrestrictedLiquidityChangesInRangeQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_id,
            position_: { pool: $pool },
            transaction_: { block_: { timestamp_gt: $from, timestamp_lte: $to } },
        }
    )]
    liquidity_changes: Vec<LiquidityChange>,
}

// whitelisted pool updates in range query struct

#[derive(QueryVariables, Debug)]
struct WhitelistedLiquidityChangesInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_id: Option<SerdeBytes>,
    whitelist: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "full-range-liquidity-amm-subgraph",
    graphql_type = "Query",
    variables = "WhitelistedLiquidityChangesInRangeVariables"
)]
struct WhitelistedLiquidityChangesInRangeQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_id,
            position_: { pool: $pool, owner_in: $whitelist },
            transaction_: { block_: { timestamp_gt: $from, timestamp_lte: $to } },
        }
    )]
    liquidity_changes: Vec<LiquidityChange>,
}

// blacklisted pool updates in range query struct

#[derive(QueryVariables, Debug)]
struct BlacklistedLiquidityChangesInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_id: Option<SerdeBytes>,
    blacklist: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "full-range-liquidity-amm-subgraph",
    graphql_type = "Query",
    variables = "BlacklistedLiquidityChangesInRangeVariables"
)]
struct BlacklistedLiquidityChangesInRangeQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_id,
            position_: { pool: $pool, owner_not_in: $blacklist },
            transaction_: { block_: { timestamp_gt: $from, timestamp_lte: $to } }
        }
    )]
    liquidity_changes: Vec<LiquidityChange>,
}

pub struct SortablePoolUpdate {
    pub id: Bytes,
    pub timestamp: NaiveDateTime,
    pub payload: FullRangePoolPositionUpdatePayload,
}

pub struct FullRangeLiquidityAmmSubgraphClient {
    pub dex: String,
    pub amm: Amm,
    client: SubgraphClient,
}

impl FullRangeLiquidityAmmSubgraphClient {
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
                    direct: None,
                    lower_tick: None,
                    upper_tick: None,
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
    ) -> Result<Vec<PoolUpdate<FullRangePoolPositionUpdatePayload>>, FetchPoolUpdatesInRangeError>
    {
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
                self.client
                    .query(WhitelistedLiquidityChangesInRangeQuery::build(
                        WhitelistedLiquidityChangesInRangeVariables {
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
                    .liquidity_changes
            } else if let Some(ref blacklist) = blacklist {
                self.client
                    .query(BlacklistedLiquidityChangesInRangeQuery::build(
                        BlacklistedLiquidityChangesInRangeVariables {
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
                    .liquidity_changes
            } else {
                self.client
                    .query(UnrestrictedLiquidityChangesInRangeQuery::build(
                        UnrestrictedLiquidityChangesInRangeVariables {
                            from,
                            to,
                            page_size: SUBGRAPH_PAGE_SIZE,
                            pool: pool_address.encode_hex_with_prefix(),
                            last_id: Some(last_id.into()),
                        },
                    ))
                    .await
                    .map_err(FetchPoolUpdatesInRangeError::Query)?
                    .liquidity_changes
            };

            last_id = if updates_in_range.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                updates_in_range.last().unwrap().id.0.clone()
            };

            for update in updates_in_range.into_iter() {
                updates.push(SortablePoolUpdate {
                    id: update.id.0,
                    timestamp: u256_to_naive_date_time(update.transaction.block.timestamp.0)
                        .map_err(FetchPoolUpdatesInRangeError::ConvertTimestamp)?,
                    payload: FullRangePoolPositionUpdatePayload {
                        id: update.position.id.0,
                        owner: update.position.owner.0,
                        delta: update.delta.0,
                    },
                });
            }

            if last_id.is_empty() {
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
                                "id": "0x05",
                                "transaction": {
                                    "block": {
                                        "timestamp": "1728016367"
                                    }
                                },
                                "delta": "66683484",
                                "position": {
                                    "id": "0x02",
                                    "owner": "0x0000000000000000000000000000000000000002"
                                }
                            },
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
                                    "owner": "0x0000000000000000000000000000000000000001"
                                }
                            },
                        ],
                    }
                }
            )))
            .up_to_n_times(1)
            .mount(&mock_server)
            .await;

        let updates = FullRangeLiquidityAmmSubgraphClient::new(
            "foo".into(),
            Amm::StableSwap,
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

        let mut updates = updates.into_iter();
        assert_eq!(
            updates.next().unwrap().payload.id,
            "0x01".parse::<Bytes>().unwrap()
        );
        assert_eq!(
            updates.next().unwrap().payload.id,
            "0x02".parse::<Bytes>().unwrap()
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
            "query UnrestrictedInitialCampaignPositionsQuery($block: Int!, $pageSize: Int!, $pool: String!, $liquidityGt: BigInt, $lastId: Bytes) {\n  positions(block: {number: $block}, first: $pageSize, where: {pool: $pool, id_gt: $lastId, liquidity_gt: $liquidityGt}) {\n    id\n    owner\n    liquidity\n  }\n}\n"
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
            "query WhitelistedInitialCampaignPositionsQuery($block: Int!, $pageSize: Int!, $pool: String!, $lastId: Bytes, $liquidityGt: BigInt, $whitelist: [Bytes!]) {\n  positions(block: {number: $block}, first: $pageSize, where: {pool: $pool, id_gt: $lastId, liquidity_gt: $liquidityGt, owner_in: $whitelist}) {\n    id\n    owner\n    liquidity\n  }\n}\n"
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
            "query BlacklistedInitialCampaignPositionsQuery($block: Int!, $pageSize: Int!, $pool: String!, $lastId: Bytes, $liquidityGt: BigInt, $blacklist: [Bytes!]) {\n  positions(block: {number: $block}, first: $pageSize, where: {pool: $pool, id_gt: $lastId, liquidity_gt: $liquidityGt, owner_not_in: $blacklist}) {\n    id\n    owner\n    liquidity\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"block\":123,\"pageSize\":10,\"pool\":\"0x0000000000000000000000000000000000000042\",\"lastId\":\"0x0000000000000000000000000000000000000000000000000000000000000000\",\"liquidityGt\":\"0\",\"blacklist\":[\"0x0000000000000000000000000000000000000003\"]}"
        );
    }

    #[test]
    fn test_pool_updates_in_range_query() {
        let operation = UnrestrictedLiquidityChangesInRangeQuery::build(
            UnrestrictedLiquidityChangesInRangeVariables {
                pool: "0x0000000000000000000000000000000000000001".into(),
                from: Some(SerdeU256("123".parse::<U256>().unwrap())),
                to: Some(SerdeU256("125".parse::<U256>().unwrap())),
                page_size: 10,
                last_id: Some(SerdeBytes(
                    "0x0000000000000000000000000000000000000000000000000000000000000000"
                        .parse::<Bytes>()
                        .unwrap(),
                )),
            },
        );
        assert_eq!(
            operation.query,
            "query UnrestrictedLiquidityChangesInRangeQuery($from: BigInt, $to: BigInt, $pageSize: Int!, $pool: String!, $lastId: Bytes) {\n  liquidityChanges(first: $pageSize, where: {id_gt: $lastId, position_: {pool: $pool}, transaction_: {block_: {timestamp_gt: $from, timestamp_lte: $to}}}) {\n    id\n    transaction {\n      block {\n        timestamp\n      }\n    }\n    delta\n    position {\n      id\n      owner\n    }\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"from\":\"123\",\"to\":\"125\",\"pageSize\":10,\"pool\":\"0x0000000000000000000000000000000000000001\",\"lastId\":\"0x0000000000000000000000000000000000000000000000000000000000000000\"}"
        );

        let operation = WhitelistedLiquidityChangesInRangeQuery::build(
            WhitelistedLiquidityChangesInRangeVariables {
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
            },
        );
        assert_eq!(
            operation.query,
            "query WhitelistedLiquidityChangesInRangeQuery($from: BigInt, $to: BigInt, $pageSize: Int!, $pool: String!, $lastId: Bytes, $whitelist: [Bytes!]) {\n  liquidityChanges(first: $pageSize, where: {id_gt: $lastId, position_: {pool: $pool, owner_in: $whitelist}, transaction_: {block_: {timestamp_gt: $from, timestamp_lte: $to}}}) {\n    id\n    transaction {\n      block {\n        timestamp\n      }\n    }\n    delta\n    position {\n      id\n      owner\n    }\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"from\":\"223\",\"to\":\"225\",\"pageSize\":12,\"pool\":\"0x0000000000000000000000000000000000000002\",\"lastId\":\"0x0000000000000000000000000000000000000000000000000000000000000031\",\"whitelist\":[\"0x0000000000000000000000000000000000000091\"]}"
        );

        let operation = BlacklistedLiquidityChangesInRangeQuery::build(
            BlacklistedLiquidityChangesInRangeVariables {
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
            },
        );
        assert_eq!(
            operation.query,
            "query BlacklistedLiquidityChangesInRangeQuery($from: BigInt, $to: BigInt, $pageSize: Int!, $pool: String!, $lastId: Bytes, $blacklist: [Bytes!]) {\n  liquidityChanges(first: $pageSize, where: {id_gt: $lastId, position_: {pool: $pool, owner_not_in: $blacklist}, transaction_: {block_: {timestamp_gt: $from, timestamp_lte: $to}}}) {\n    id\n    transaction {\n      block {\n        timestamp\n      }\n    }\n    delta\n    position {\n      id\n      owner\n    }\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"from\":\"253\",\"to\":\"275\",\"pageSize\":17,\"pool\":\"0x0000000000000000000000000000000000000003\",\"lastId\":\"0x0000000000000000000000000000000000000000000000000000000000000071\",\"blacklist\":[\"0x0000000000000000000000000000000000000191\"]}"
        );
    }
}
