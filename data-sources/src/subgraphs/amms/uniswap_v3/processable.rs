use std::collections::HashMap;

use alloy::{
    hex::ToHexExt,
    primitives::{Bytes, U256},
};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use futures::{StreamExt, stream::FuturesUnordered};
use metrom_commons::{
    types::{
        address::Address,
        amm_pool_id::AmmPoolId,
        positions::{
            ConcentratedAmmPoolLiquidityPosition, ConcentratedAmmPoolLiquidityPositions,
            TokenizedVaultPosition,
        },
        serde::{SerdeAddress, SerdeBytes, SerdeI256, SerdeU256},
    },
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};
use tracing::Instrument;

use crate::{
    subgraphs::{PAGE_SIZE, uniswap_v3_amm_subgraph_schema as schema},
    traits::{
        Update,
        amm::concentrated_liquidity::{
            ConcentratedAmmPoolUpdateEvent, ConcentratedLiquidityAmmPool,
            ConcentratedLiquidityProcessableAmmDataSource, TokenAddressWithDecimals,
        },
    },
    utils::SortableUpdate,
};

use super::UniswapV3SubgraphClient;

// pool information query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-subgraph", graphql_type = "Token")]
struct Token {
    id: SerdeAddress,
    decimals: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-subgraph", graphql_type = "Pool")]
struct PoolInformation {
    tick: i32,
    sqrt_price_x96: SerdeU256,
    token0: Token,
    token1: Token,
}

#[derive(QueryVariables, Debug)]
struct PoolInformationAtBlockVariables {
    pool: cynic::Id,
    block: i32,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "uniswap-v3-amm-subgraph",
    graphql_type = "Query",
    variables = "PoolInformationAtBlockVariables"
)]
struct PoolInformationAtBlockQuery {
    #[arguments(id: $pool, block: { number: $block })]
    pool: Option<PoolInformation>,
}

// initial campaign positions query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-subgraph", graphql_type = "Position")]
struct PositionAtBlock {
    id: SerdeBytes,
    owner: SerdeAddress,
    lower_tick: i32,
    upper_tick: i32,
    liquidity: SerdeU256,
    direct: bool,
}

#[derive(QueryVariables, Debug)]
struct PositionsAtBlockVariables {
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
    variables = "PositionsAtBlockVariables"
)]
struct PositionsAtBlockQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { pool: $pool, id_gt: $last_id, liquidity_gt: $liquidity_gt }
    )]
    positions: Vec<PositionAtBlock>,
}

// pool updates in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "uniswap-v3-amm-subgraph", graphql_type = "Position")]
struct LiquidityChangeEventPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    lower_tick: i32,
    upper_tick: i32,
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
#[cynic(schema = "uniswap-v3-amm-subgraph", graphql_type = "SwapChange")]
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
    last_liquidity_change_id: Option<SerdeBytes>,
    last_liquidity_transfer_id: Option<SerdeBytes>,
    last_swap_change_id: Option<SerdeBytes>,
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
            position_: {
                pool: $pool,
                // FIXME: for now direct positions are ignored, address this once direct
                // positions and ALMs are supported
                direct: false
            },
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    liquidity_changes: Vec<LiquidityChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_transfer_id,
            position_: {
                pool: $pool,
                // FIXME: for now direct positions are ignored, address this once direct
                // positions and ALMs are supported
                direct: false
            },
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    liquidity_transfers: Vec<LiquidityTransfer>,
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
impl ConcentratedLiquidityProcessableAmmDataSource for UniswapV3SubgraphClient {
    async fn fetch_concentrated_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityAmmPool> {
        let pool = pool_id.encode_hex_with_prefix();

        let PoolInformation {
            tick,
            sqrt_price_x96,
            token0,
            token1,
        } = self
            .client
            .query(PoolInformationAtBlockQuery::build(
                PoolInformationAtBlockVariables {
                    pool: pool.into(),
                    block: block_number as i32,
                },
            ))
            .in_current_span()
            .await?
            .pool
            .with_context(|| {
                format!("No pool with id {pool_id} on Uniswap v3 at block number {block_number}")
            })?;

        Ok(ConcentratedLiquidityAmmPool {
            token0: TokenAddressWithDecimals {
                address: token0.id.0,
                decimals: token0.decimals,
            },
            token1: TokenAddressWithDecimals {
                address: token1.id.0,
                decimals: token1.decimals,
            },
            tick,
            sqrt_price_x96: sqrt_price_x96.0,
        })
    }

    async fn fetch_concentrated_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
        let mut last_id = Bytes::new();
        let mut alm_positions: HashMap<Address, TokenizedVaultPosition> = HashMap::new();

        let mut futures = self
            .alms
            .iter()
            .map(|alm| alm.fetch_positions_at_block(block_number, pool_id))
            .collect::<FuturesUnordered<_>>();

        while let Some(result) = futures.next().await {
            alm_positions.extend(result.context("Could not fetch ALM positions")?.into_iter());
        }

        let mut positions = ConcentratedAmmPoolLiquidityPositions::default();

        loop {
            let subgraph_positions = self
                .client
                .query(PositionsAtBlockQuery::build(PositionsAtBlockVariables {
                    block: block_number as i32,
                    page_size: PAGE_SIZE as i32,
                    pool: pool_id.encode_hex_with_prefix(),
                    last_id: Some(last_id.into()),
                    liquidity_gt: Some(U256::ZERO.into()),
                }))
                .in_current_span()
                .await?
                .positions;

            last_id = if subgraph_positions.len() < PAGE_SIZE {
                Bytes::new()
            } else {
                subgraph_positions.last().unwrap().id.0.clone()
            };

            for subgraph_position in subgraph_positions.into_iter() {
                positions.insert_base(ConcentratedAmmPoolLiquidityPosition {
                    id: subgraph_position.id.0,
                    owner: subgraph_position.owner.0,
                    liquidity: subgraph_position.liquidity.0,
                    lower_tick: subgraph_position.lower_tick,
                    upper_tick: subgraph_position.upper_tick,
                    tokenized_vault_id: if subgraph_position.direct {
                        // We only accept direct positions that are owned by verified and
                        // supported ALM vaults, the rest we ignore
                        if !alm_positions.contains_key(&subgraph_position.owner.0) {
                            continue;
                        }

                        Some(subgraph_position.owner.0.into())
                    } else {
                        None
                    },
                });
            }

            if last_id.is_empty() {
                break;
            }
        }

        for alm_position in alm_positions.into_values() {
            positions.insert_tokenized_vault(alm_position)?;
        }

        Ok(positions)
    }

    async fn fetch_concentrated_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>> {
        if to <= from {
            anyhow::bail!("Invalid range given: to ({to}) is befor or same of from ({from})");
        }

        let mut updates = vec![];

        let mut futures = self
            .alms
            .iter()
            .map(|alm| alm.fetch_updates_in_range(pool_id, from, to))
            .collect::<FuturesUnordered<_>>();

        while let Some(result) = futures.next().await {
            for update in result.context("Could not fetch ALM events")?.into_iter() {
                updates.extend(SortableUpdate::new_raw(
                    update.id,
                    Update {
                        timestamp: update.update.timestamp,
                        event: ConcentratedAmmPoolUpdateEvent::TokenizedVault(update.update.event),
                    },
                ));
            }
        }

        let page_size = PAGE_SIZE / 4;

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let mut last_liquidity_transfer_id = Bytes::new();
        let mut last_liquidity_change_id = Bytes::new();
        let mut last_swap_change_id = Bytes::new();

        loop {
            let response = self
                .client
                .query(PoolEventsInRangeQuery::build(PoolEventsInRangeVariables {
                    from,
                    to,
                    page_size: page_size as i32,
                    pool: pool_id.encode_hex_with_prefix(),
                    last_liquidity_change_id: Some(last_liquidity_change_id.clone().into()),
                    last_liquidity_transfer_id: Some(last_liquidity_transfer_id.clone().into()),
                    last_swap_change_id: Some(last_swap_change_id.clone().into()),
                }))
                .in_current_span()
                .await?;

            if let Some(last) = response.liquidity_changes.last() {
                last_liquidity_change_id = last.id.0.clone();
            }
            if let Some(last) = response.liquidity_transfers.last() {
                last_liquidity_transfer_id = last.id.0.clone();
            }
            if let Some(last) = response.swap_changes.last() {
                last_swap_change_id = last.id.0.clone();
            }

            let should_break = response.liquidity_changes.len() < page_size
                && response.liquidity_transfers.len() < page_size
                && response.swap_changes.len() < page_size;

            for liquidity_change in response.liquidity_changes.into_iter() {
                updates.push(SortableUpdate::new(
                    liquidity_change.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(liquidity_change.timestamp.0)?,
                        event: ConcentratedAmmPoolUpdateEvent::LiquidityChange {
                            position_id: liquidity_change.position.id.0,
                            owner: liquidity_change.position.owner.0,
                            lower_tick: liquidity_change.position.lower_tick,
                            upper_tick: liquidity_change.position.upper_tick,
                            delta: liquidity_change.delta.0,
                            tokenized_vault_id: None,
                        },
                    },
                )?);
            }

            for liquidity_transfer in response.liquidity_transfers.into_iter() {
                updates.push(SortableUpdate::new(
                    liquidity_transfer.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(liquidity_transfer.timestamp.0)?,
                        event: ConcentratedAmmPoolUpdateEvent::LiquidityTransfer {
                            position_id: liquidity_transfer.position.id.0,
                            to: liquidity_transfer.to.0,
                        },
                    },
                )?);
            }

            for tick_change in response.swap_changes.into_iter() {
                updates.push(SortableUpdate::new(
                    tick_change.id.0,
                    Update {
                        timestamp: u256_to_naive_date_time(tick_change.timestamp.0)?,
                        event: ConcentratedAmmPoolUpdateEvent::SwapChange {
                            tick: tick_change.tick,
                            sqrt_price_x96: tick_change.sqrt_price_x96.0,
                        },
                    },
                )?);
            }

            if should_break {
                break;
            }
        }

        updates.sort_by_key(|update| update.id);

        Ok(updates
            .into_iter()
            .map(|sortable| sortable.update)
            .collect())
    }
}

#[cfg(test)]
mod test {
    use chrono::Utc;
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

    use metrom_commons::types::address::Address;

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
                                "timestamp": "1728016367",
                                "delta": "63264451473160",
                                "position": {
                                    "id": "0x01",
                                    "owner": "0x0000000000000000000000000000000000000001",
                                    "direct": false,
                                    "lowerTick": 253287,
                                    "upperTick": 253307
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
                                    "lowerTick": 253288,
                                    "upperTick": 2533190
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
                        "swapChanges": [
                            {
                                "id": "0x02",
                                "timestamp": "1728016367",
                                "tick": 276224,
                                "sqrtPriceX96": "10000000000"
                            },
                            {
                                "id": "0x08",
                                "timestamp": "1728016367",
                                "tick": 73263,
                                "sqrtPriceX96": "10000000000"
                            }
                        ]
                    }
                }
            )))
            .up_to_n_times(1)
            .mount(&mock_server)
            .await;

        let updates = UniswapV3SubgraphClient::new(mock_server.uri(), vec![])
            .unwrap()
            .fetch_concentrated_updates_in_range(
                Address::ZERO_B160.into(),
                Utc::now().naive_utc(),
                Utc::now().naive_utc(),
            )
            .await
            .unwrap();

        assert_eq!(updates.len(), 5);

        let mut updates = updates.into_iter();
        assert!(matches!(
            updates.next().unwrap().event,
            ConcentratedAmmPoolUpdateEvent::LiquidityChange { position_id: id, .. }
                if id == "0x01".parse::<Bytes>().unwrap()
        ));
        assert!(matches!(
            updates.next().unwrap().event,
            ConcentratedAmmPoolUpdateEvent::SwapChange { tick, .. } if tick == 276224
        ));
        assert!(matches!(
            updates.next().unwrap().event,
            ConcentratedAmmPoolUpdateEvent::LiquidityTransfer { position_id, to }
                if position_id == "0x01".parse::<Bytes>().unwrap() && to == "0x0000000000000000000000000000000000000090".parse::<Address>().unwrap()
        ));
        assert!(matches!(
            updates.next().unwrap().event,
            ConcentratedAmmPoolUpdateEvent::LiquidityChange { position_id: id, .. }
                if id == "0x02".parse::<Bytes>().unwrap()
        ));
        assert!(matches!(
            updates.next().unwrap().event,
            ConcentratedAmmPoolUpdateEvent::SwapChange { tick, .. } if tick == 73263
        ));
    }
}
