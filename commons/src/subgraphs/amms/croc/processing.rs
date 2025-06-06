use alloy::primitives::{Bytes, U256};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use tracing::Instrument;

use crate::{
    subgraphs::{
        amms::ConcentratedLiquidityProcessingAmmSubgraphClient, croc_amm_subgraph_schema as schema,
        SerdeAddress, SerdeBytes, SerdeI256, SerdeU256,
    },
    types::{
        amm_pool_id::AmmPoolId,
        positions::{ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions},
        updates::{ConcentratedAmmPoolUpdateEvent, Update},
    },
    utils::{naive_date_time_to_u256, u256_to_naive_date_time, MAX_TICK, MIN_TICK},
};

use super::CrocSubgraphClient;

// initial campaign positions query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "croc-amm-subgraph", graphql_type = "Position")]
struct InitialCampaignPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    lower_tick: Option<i32>,
    upper_tick: Option<i32>,
    concentrated_liquidity: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct InitialCampaignPositionsVariables {
    block: i32,
    page_size: i32,
    pool: String,
    concentrated_liquidity_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "croc-amm-subgraph",
    graphql_type = "Query",
    variables = "InitialCampaignPositionsVariables"
)]
struct InitialCampaignPositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { pool: $pool, id_gt: $last_id, concentratedLiquidity_gt: $concentrated_liquidity_gt }
    )]
    positions: Vec<InitialCampaignPosition>,
}

// pool updates in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "croc-amm-subgraph", graphql_type = "Position")]
struct LiquidityChangeEventPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    lower_tick: Option<i32>,
    upper_tick: Option<i32>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "croc-amm-subgraph", graphql_type = "LiquidityChange")]
struct LiquidityChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    concentrated_delta: SerdeI256,
    position: LiquidityChangeEventPosition,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "croc-amm-subgraph", graphql_type = "SwapChange")]
struct SwapChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    tick: i32,
    sqrt_price_x96: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct PoolEventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    concentrated_delta_not: Option<SerdeU256>,
    last_liquidity_change_id: Option<SerdeBytes>,
    last_swap_change_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "croc-amm-subgraph",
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
            timestamp_lte: $to,
            concentratedDelta_not: $concentrated_delta_not
        }
    )]
    liquidity_changes: Vec<LiquidityChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_swap_change_id,
            pool: $pool,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    swap_changes: Vec<SwapChange>,
}

#[async_trait::async_trait]
impl ConcentratedLiquidityProcessingAmmSubgraphClient for CrocSubgraphClient {
    async fn fetch_initial_campaign_positions(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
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
                        concentrated_liquidity_gt: Some(U256::ZERO.into()),
                        last_id: Some(last_id.into()),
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
                    liquidity: initial_position.concentrated_liquidity.0,
                    lower_tick: initial_position.lower_tick.unwrap_or(MIN_TICK),
                    upper_tick: initial_position.upper_tick.unwrap_or(MAX_TICK),
                    alm_strategy_id: None,
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions.into())
    }

    async fn fetch_pool_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>> {
        if to <= from {
            anyhow::bail!("Invalid range given: to ({to}) is befor or same of from ({from})");
        }

        let page_size = self.page_size / 2;

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let mut last_liquidity_change_id = Bytes::new();
        let mut last_swap_change_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let response = self
                .client
                .query(PoolEventsInRangeQuery::build(PoolEventsInRangeVariables {
                    from,
                    to,
                    page_size: self.page_size as i32,
                    pool: pool_id.encode_hex_with_prefix(),
                    concentrated_delta_not: Some(U256::ZERO.into()),
                    last_liquidity_change_id: Some(last_liquidity_change_id.clone().into()),
                    last_swap_change_id: Some(last_swap_change_id.clone().into()),
                }))
                .in_current_span()
                .await?;

            if let Some(last) = response.liquidity_changes.last() {
                last_liquidity_change_id = last.id.0.clone();
            }
            if let Some(last) = response.swap_changes.last() {
                last_swap_change_id = last.id.0.clone();
            }

            let should_break = response.liquidity_changes.len() < page_size
                && response.swap_changes.len() < page_size;

            for liquidity_change in response.liquidity_changes.into_iter() {
                updates.push(Update {
                    timestamp: u256_to_naive_date_time(liquidity_change.timestamp.0)?,
                    event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                        position_id: liquidity_change.position.id.0,
                        owner: liquidity_change.position.owner.0,
                        lower_tick: liquidity_change.position.lower_tick.unwrap_or(MIN_TICK),
                        upper_tick: liquidity_change.position.upper_tick.unwrap_or(MAX_TICK),
                        delta: liquidity_change.concentrated_delta.0,
                        alm_strategy_id: None,
                    },
                });
            }

            for swap_change in response.swap_changes.into_iter() {
                updates.push(Update {
                    timestamp: u256_to_naive_date_time(swap_change.timestamp.0)?,
                    event: ConcentratedAmmPoolUpdateEvent::SwapChange {
                        tick: swap_change.tick,
                        sqrt_price_x96: swap_change.sqrt_price_x96.0,
                    },
                });
            }

            if should_break {
                break;
            }
        }

        updates.sort_by_key(|update| update.timestamp);

        Ok(updates.into_iter().collect())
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

        // in the following response we don't care about the transaction timestamp,
        // since the ordering is exclusively done by event id
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!(
                {
                    "data": {
                        "liquidityChanges": [
                            {
                                "id": "0x01",
                                "timestamp": "1",
                                "concentratedDelta": "63264451473160",
                                "position": {
                                    "id": "0x01",
                                    "owner": "0x0000000000000000000000000000000000000001",
                                    "lowerTick": 253287,
                                    "upperTick": 253307
                                }
                            },
                            {
                                "id": "0x05",
                                "timestamp": "5",
                                "concentratedDelta": "66683484",
                                "position": {
                                    "id": "0x02",
                                    "owner": "0x0000000000000000000000000000000000000002",
                                    "lowerTick": 253288,
                                    "upperTick": 2533190
                                }
                            },
                        ],
                        "swapChanges": [
                            {
                                "id": "0x02",
                                "timestamp": "2",
                                "tick": 276224,
                                "sqrtPriceX96": "276224",
                            },
                            {
                                "id": "0x08",
                                "timestamp": "8",
                                "tick": 73263,
                                "sqrtPriceX96": "1000000"
                            }
                        ]
                    }
                }
            )))
            .up_to_n_times(1)
            .mount(&mock_server)
            .await;

        let updates = CrocSubgraphClient::new(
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

        assert_eq!(updates.len(), 4);

        let mut updates = updates.into_iter();
        assert!(matches!(
            updates.next().unwrap().event,
            ConcentratedAmmPoolUpdateEvent::LiquidityChange { position_id: id, owner: _, lower_tick: _, upper_tick: _, delta: _, alm_strategy_id: _ }
                if id == "0x01".parse::<Bytes>().unwrap()
        ));
        assert!(matches!(
            updates.next().unwrap().event,
            ConcentratedAmmPoolUpdateEvent::SwapChange { tick, .. } if tick == 276224
        ));
        assert!(matches!(
            updates.next().unwrap().event,
            ConcentratedAmmPoolUpdateEvent::LiquidityChange { position_id: id, owner: _, lower_tick: _, upper_tick: _, delta: _, alm_strategy_id: _ }
                if id == "0x02".parse::<Bytes>().unwrap()
        ));
        assert!(matches!(
            updates.next().unwrap().event,
            ConcentratedAmmPoolUpdateEvent::SwapChange { tick, .. } if tick == 73263
        ));
    }
}
