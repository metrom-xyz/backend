use alloy::{
    hex::ToHexExt,
    primitives::{Address, Bytes, I256, U256},
};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{
        stableswap_amm_subgraph_schema as schema, SerdeAddress, SerdeBytes, SerdeI256, SerdeU256,
    },
    types::amm::Amm,
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};
use tracing::Instrument;

use crate::{
    constants::{SUBGRAPH_MAX_RPS, SUBGRAPH_PAGE_SIZE, SUBGRAPH_TIMEOUT},
    subgraph::amms::{
        AmmSubgraph, FetchInitialCampaignAmmPoolLiquidityPositionsError, FetchPoolTickAtBlockError,
        FetchPoolUpdatesInRangeError,
    },
    types::{
        positions::AmmPoolLiquidityPosition,
        updates::{AmmPoolUpdate, AmmPoolUpdatePayload, StableSwapAmmPoolUpdatePayload},
    },
};

// initial campaign positions unrestricted query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "stableswap-amm-subgraph", graphql_type = "Position")]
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
    schema = "stableswap-amm-subgraph",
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
            liquidity_gt: $liquidity_gt
        }
    )]
    positions: Vec<InitialCampaignPosition>,
}

// pool updates in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "stableswap-amm-subgraph", graphql_type = "Position")]
struct LiquidityChangeEventPosition {
    owner: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "stableswap-amm-subgraph", graphql_type = "LiquidityChange")]
struct LiquidityChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    delta: SerdeI256,
    position: LiquidityChangeEventPosition,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "stableswap-amm-subgraph", graphql_type = "LiquidityTransfer")]
struct LiquidityTransfer {
    id: SerdeBytes,
    timestamp: SerdeU256,
    from: SerdeAddress,
    to: SerdeAddress,
    amount: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PoolUpdatesInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_liquidity_change_id: Option<SerdeBytes>,
    last_liquidity_transfer_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "stableswap-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolUpdatesInRangeVariables"
)]
struct PoolUpdatesInRangeQuery {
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

pub struct SortableAmmPoolUpdate {
    pub id: Bytes,
    pub timestamp: NaiveDateTime,
    pub payload: StableSwapAmmPoolUpdatePayload,
}

pub struct StableSwapLiquidityAmmSubgraphClient {
    pub dex: String,
    pub amm: Amm,
    client: SubgraphClient,
}

impl StableSwapLiquidityAmmSubgraphClient {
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
}

#[async_trait::async_trait]
impl AmmSubgraph for StableSwapLiquidityAmmSubgraphClient {
    async fn fetch_pool_tick_at_block(
        &self,
        _block_number: i64,
        _pool_address: Address,
    ) -> Result<Option<I256>, FetchPoolTickAtBlockError> {
        // no tick for full range pools
        Ok(None)
    }

    async fn fetch_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_address: Address,
    ) -> Result<Vec<AmmPoolLiquidityPosition>, FetchInitialCampaignAmmPoolLiquidityPositionsError>
    {
        let mut last_id = Bytes::new();

        let mut positions = vec![];
        loop {
            let initial_positions = self
                .client
                .query(InitialCampaignPositionsQuery::build(
                    InitialCampaignPositionsVariables {
                        block: block_number as i32,
                        page_size: SUBGRAPH_PAGE_SIZE,
                        pool: pool_address.encode_hex_with_prefix(),
                        last_id: Some(last_id.into()),
                        liquidity_gt: Some(U256::ZERO.into()),
                    },
                ))
                .in_current_span()
                .await
                .map_err(FetchInitialCampaignAmmPoolLiquidityPositionsError::Query)?
                .positions;

            last_id = if initial_positions.len() < SUBGRAPH_PAGE_SIZE as usize {
                Bytes::new()
            } else {
                initial_positions.last().unwrap().id.0.clone()
            };

            for initial_position in initial_positions.into_iter() {
                positions.push(AmmPoolLiquidityPosition {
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

    async fn fetch_pool_updates_in_range(
        &self,
        pool_address: Address,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> Result<Vec<AmmPoolUpdate>, FetchPoolUpdatesInRangeError> {
        if to <= from {
            return Err(FetchPoolUpdatesInRangeError::InvalidRange(to, from));
        }

        let page_size = SUBGRAPH_PAGE_SIZE / 2;

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let mut last_liquidity_change_id = Bytes::new();
        let mut last_liquidity_transfer_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let response = self
                .client
                .query(PoolUpdatesInRangeQuery::build(
                    PoolUpdatesInRangeVariables {
                        from,
                        to,
                        page_size,
                        pool: pool_address.encode_hex_with_prefix(),
                        last_liquidity_change_id: Some(last_liquidity_change_id.clone().into()),
                        last_liquidity_transfer_id: Some(last_liquidity_transfer_id.clone().into()),
                    },
                ))
                .in_current_span()
                .await
                .map_err(FetchPoolUpdatesInRangeError::Query)?;

            if let Some(last) = response.liquidity_changes.last() {
                last_liquidity_change_id = last.id.0.clone();
            }
            if let Some(last) = response.liquidity_transfers.last() {
                last_liquidity_transfer_id = last.id.0.clone();
            }

            let should_break = response.liquidity_changes.len() < page_size as usize
                && response.liquidity_transfers.len() < page_size as usize;

            for liquidity_change in response.liquidity_changes.into_iter() {
                updates.push(SortableAmmPoolUpdate {
                    id: liquidity_change.id.0,
                    timestamp: u256_to_naive_date_time(liquidity_change.timestamp.0)
                        .map_err(FetchPoolUpdatesInRangeError::ConvertTimestamp)?,
                    payload: StableSwapAmmPoolUpdatePayload::Liquidity {
                        owner: liquidity_change.position.owner.0,
                        delta: liquidity_change.delta.0,
                    },
                });
            }

            for liquidity_transfer in response.liquidity_transfers.into_iter() {
                updates.push(SortableAmmPoolUpdate {
                    id: liquidity_transfer.id.0,
                    timestamp: u256_to_naive_date_time(liquidity_transfer.timestamp.0)
                        .map_err(FetchPoolUpdatesInRangeError::ConvertTimestamp)?,
                    payload: StableSwapAmmPoolUpdatePayload::Transfer {
                        from: liquidity_transfer.from.0,
                        to: liquidity_transfer.to.0,
                        amount: liquidity_transfer.amount.0,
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
            .map(|update| AmmPoolUpdate {
                timestamp: update.timestamp,
                payload: AmmPoolUpdatePayload::StableSwap(update.payload),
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
                                "timestamp": "1728016367",
                                "delta": "66683484",
                                "position": {
                                    "owner": "0x0000000000000000000000000000000000000002"
                                }
                            },
                            {
                                "id": "0x01",
                                "timestamp": "1728016367",
                                "delta": "63264451473160",
                                "position": {
                                    "owner": "0x0000000000000000000000000000000000000001"
                                }
                            },
                        ],
                        "liquidityTransfers": [
                            {
                                "id": "0x03",
                                "timestamp": "1728016367",
                                "from": "0x0000000000000000000000000000000000000009",
                                "to": "0x0000000000000000000000000000000000000090",
                                "amount": "1000000",
                                "position": {
                                    "id": "0x01",
                                }
                            },
                        ],
                    }
                }
            )))
            .up_to_n_times(1)
            .mount(&mock_server)
            .await;

        let updates = StableSwapLiquidityAmmSubgraphClient::new(
            "foo".into(),
            Amm::StableSwap,
            mock_server.uri(),
        )
        .unwrap()
        .fetch_pool_updates_in_range(
            Address::ZERO,
            Utc::now().naive_utc(),
            Utc::now().naive_utc(),
        )
        .await
        .unwrap();

        let mut updates = updates.into_iter();
        assert!(matches!(
            updates.next().unwrap().payload,
            AmmPoolUpdatePayload::StableSwap(
                StableSwapAmmPoolUpdatePayload::Liquidity { owner, delta: _ }
            ) if owner == "0x0000000000000000000000000000000000000001".parse::<Address>().unwrap()
        ));
        assert!(matches!(
            updates.next().unwrap().payload,
            AmmPoolUpdatePayload::StableSwap(
                StableSwapAmmPoolUpdatePayload::Transfer { from, to, amount }
            ) if from == "0x0000000000000000000000000000000000000009".parse::<Address>().unwrap() &&
                    to == "0x0000000000000000000000000000000000000090".parse::<Address>().unwrap() &&
                    amount == ruint::uint!(1_000_000_U256)
        ));
        matches!(
            updates.next().unwrap().payload,
            AmmPoolUpdatePayload::StableSwap(
                StableSwapAmmPoolUpdatePayload::Liquidity { owner, delta: _ }
            ) if owner == "0x0000000000000000000000000000000000000002".parse::<Address>().unwrap()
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
            "query InitialCampaignPositionsQuery($block: Int!, $pageSize: Int!, $pool: String!, $liquidityGt: BigInt, $lastId: Bytes) {\n  positions(block: {number: $block}, first: $pageSize, where: {pool: $pool, id_gt: $lastId, liquidity_gt: $liquidityGt}) {\n    id\n    owner\n    liquidity\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"block\":123,\"pageSize\":10,\"pool\":\"0x0000000000000000000000000000000000000001\",\"liquidityGt\":\"0\",\"lastId\":\"0x0000000000000000000000000000000000000000000000000000000000000000\"}"
        );
    }

    #[test]
    fn test_pool_updates_in_range_query() {
        let operation = PoolUpdatesInRangeQuery::build(PoolUpdatesInRangeVariables {
            pool: "0x0000000000000000000000000000000000000001".into(),
            from: Some(SerdeU256("123".parse::<U256>().unwrap())),
            to: Some(SerdeU256("125".parse::<U256>().unwrap())),
            page_size: 10,
            last_liquidity_change_id: Some(SerdeBytes(
                "0x0000000000000000000000000000000000000000000000000000000000000000"
                    .parse::<Bytes>()
                    .unwrap(),
            )),
            last_liquidity_transfer_id: Some(SerdeBytes(
                "0x0000000000000000000000000000000000000000000000000000000000000001"
                    .parse::<Bytes>()
                    .unwrap(),
            )),
        });
        assert_eq!(
            operation.query,
            "query PoolUpdatesInRangeQuery($from: BigInt, $to: BigInt, $pageSize: Int!, $pool: String!, $lastLiquidityChangeId: Bytes, $lastLiquidityTransferId: Bytes) {\n  liquidityChanges(first: $pageSize, where: {id_gt: $lastLiquidityChangeId, position_: {pool: $pool}, timestamp_gt: $from, timestamp_lte: $to}) {\n    id\n    timestamp\n    delta\n    position {\n      owner\n    }\n  }\n  liquidityTransfers(first: $pageSize, where: {id_gt: $lastLiquidityTransferId, pool: $pool, timestamp_gt: $from, timestamp_lte: $to}) {\n    id\n    timestamp\n    from\n    to\n    amount\n  }\n}\n"
        );
        assert_eq!(
            serde_json::to_string(&operation.variables).unwrap(),
            "{\"from\":\"123\",\"to\":\"125\",\"pageSize\":10,\"pool\":\"0x0000000000000000000000000000000000000001\",\"lastLiquidityChangeId\":\"0x0000000000000000000000000000000000000000000000000000000000000000\",\"lastLiquidityTransferId\":\"0x0000000000000000000000000000000000000000000000000000000000000001\"}"
        );
    }
}
