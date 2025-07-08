use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use alloy::primitives::{Address, Bytes, U256, utils::format_units};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use tracing::Instrument;

use crate::{
    clients::subgraph::{SubgraphClient, SubgraphClientError},
    subgraphs::{SerdeAddress, SerdeBytes, SerdeI256, SerdeU256, gmx_v1_subgraph_schema as schema},
    types::{
        positions::{BaseWeightedPosition, BaseWeightedPositions, TokenizedVaultPosition},
        updates::{FullRangeAmmPoolUpdateEvent, Update},
    },
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};

use super::SortableUpdate;

// common query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "gmx-v1-subgraph", graphql_type = "TokenizedVault")]
struct WrappedTokenizedVaultId {
    id: SerdeBytes,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "gmx-v1-subgraph", graphql_type = "Position")]
struct Position {
    id: SerdeAddress,
    scaled_usd_value: SerdeU256,
    tokenized_vault: Option<WrappedTokenizedVaultId>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "gmx-v1-subgraph", graphql_type = "TokenizedVaultPosition")]
struct SubgraphTokenizedVaultPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    shares: SerdeU256,
    vault: WrappedTokenizedVaultId,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "gmx-v1-subgraph", graphql_type = "LiquidityChange")]
struct LiquidityChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    owner: SerdeAddress,
    tokenized_vault_id: Option<SerdeBytes>,
    scaled_usd_value_delta: SerdeI256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "gmx-v1-subgraph", graphql_type = "LiquidityTransfer")]
struct LiquidityTransfer {
    id: SerdeBytes,
    timestamp: SerdeU256,
    from: SerdeAddress,
    to: SerdeAddress,
    scaled_usd_value: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "gmx-v1-subgraph",
    graphql_type = "TokenizedVaultPositionChange"
)]
struct TokenizedVaultPositionChange {
    id: SerdeBytes,
    owner: SerdeAddress,
    timestamp: SerdeU256,
    delta: SerdeI256,
    tokenized_vault_id: SerdeBytes,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "gmx-v1-subgraph",
    graphql_type = "TokenizedVaultPositionTransfer"
)]
struct TokenizedVaultPositionTransfer {
    id: SerdeBytes,
    timestamp: SerdeU256,
    from: SerdeAddress,
    to: SerdeAddress,
    amount: SerdeU256,
    tokenized_vault_id: SerdeBytes,
}

// updates in range query structs

#[derive(QueryVariables, Debug)]
struct EventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    last_liquidity_change_id: Option<SerdeBytes>,
    last_liquidity_transfer_id: Option<SerdeBytes>,
    last_tokenized_vault_position_change_id: Option<SerdeBytes>,
    last_tokenized_vault_position_transfer_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "gmx-v1-subgraph",
    graphql_type = "Query",
    variables = "EventsInRangeVariables"
)]
struct EventsInRangeQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_change_id,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    liquidity_changes: Vec<LiquidityChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_transfer_id,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    liquidity_transfers: Vec<LiquidityTransfer>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_tokenized_vault_position_change_id,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    tokenized_vault_position_changes: Vec<TokenizedVaultPositionChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_tokenized_vault_position_transfer_id,
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    tokenized_vault_position_transfers: Vec<TokenizedVaultPositionTransfer>,
}

// positions at block query structs

#[derive(QueryVariables, Debug)]
struct StandalonePositionsVariables {
    block: i32,
    page_size: i32,
    tvl_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "gmx-v1-subgraph",
    graphql_type = "Query",
    variables = "StandalonePositionsVariables"
)]
struct StandalonePositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { id_gt: $last_id, tvl_gt: $tvl_gt }
    )]
    positions: Vec<Position>,
}

#[derive(QueryVariables, Debug)]
struct TokenizedVaultPositionsVariables {
    block: i32,
    page_size: i32,
    shares_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "gmx-v1-subgraph",
    graphql_type = "Query",
    variables = "TokenizedVaultPositionsVariables"
)]
struct TokenizedVaultPositionsQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { id_gt: $last_id, shares_gt: $shares_gt }
    )]
    tokenized_vault_positions: Vec<SubgraphTokenizedVaultPosition>,
}

// collaterals query struct

#[derive(Debug)]
pub struct PartiallyResolvedGmxV1Collateral {
    pub name: String,
    pub symbol: String,
    pub decimals: i32,
    pub tvl: U256,
    pub usd_tvl: f64,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "gmx-v1-subgraph", graphql_type = "Collateral")]
struct SubgraphCollateral {
    id: SerdeAddress,
    name: String,
    symbol: String,
    decimals: i32,
    tvl: SerdeU256,
    usd_tvl: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct CollateralsQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "gmx-v1-subgraph",
    graphql_type = "Query",
    variables = "CollateralsQueryVariables"
)]
struct CollateralsQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id })]
    collaterals: Vec<SubgraphCollateral>,
}

#[derive(QueryVariables, Debug)]
struct CollateralsByAddressQueryVariables {
    page_size: Option<i32>,
    last_id: Option<SerdeAddress>,
    id_in: Option<Vec<SerdeAddress>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "liquity-v2-subgraph",
    graphql_type = "Query",
    variables = "CollateralsByAddressQueryVariables"
)]
struct CollateralsByAddressQuery {
    #[arguments(first: $page_size, where: { id_gt: $last_id, id_in: $id_in })]
    collaterals: Vec<SubgraphCollateral>,
}

pub struct GmxV1SubgraphClient {
    pub brand: String,
    client: SubgraphClient,
    page_size: usize,
}

impl GmxV1SubgraphClient {
    pub fn new(
        brand: String,
        url: String,
        timeout: Duration,
        max_rps: u32,
        page_size: usize,
    ) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            brand,
            client: SubgraphClient::new(url, timeout, max_rps)?,
            page_size,
        })
    }

    pub async fn fetch_positions_at_block(
        &self,
        block_number: i64,
    ) -> anyhow::Result<BaseWeightedPositions> {
        let mut last_id = Address::ZERO;

        let mut positions = BaseWeightedPositions::default();

        loop {
            let initial_positions = self
                .client
                .query(StandalonePositionsQuery::build(
                    StandalonePositionsVariables {
                        block: block_number as i32,
                        page_size: self.page_size as i32,
                        tvl_gt: Some(U256::ZERO.into()),
                        last_id: Some(SerdeBytes(last_id.0.into())),
                    },
                ))
                .in_current_span()
                .await?
                .positions;

            last_id = if initial_positions.len() < self.page_size {
                Address::ZERO
            } else {
                initial_positions.last().unwrap().id.0
            };

            for initial_position in initial_positions.into_iter() {
                positions.insert_base(BaseWeightedPosition {
                    id: initial_position.id.0.0.into(),
                    owner: initial_position.id.0,
                    weight: initial_position.scaled_usd_value.0,
                    tokenized_vault_id: initial_position
                        .tokenized_vault
                        .map(|vault| vault.id.0.0.into()),
                });
            }

            if last_id.is_zero() {
                break;
            }
        }

        let mut last_id = Bytes::new();

        loop {
            let initial_positions = self
                .client
                .query(TokenizedVaultPositionsQuery::build(
                    TokenizedVaultPositionsVariables {
                        block: block_number as i32,
                        page_size: self.page_size as i32,
                        shares_gt: Some(U256::ZERO.into()),
                        last_id: Some(last_id.into()),
                    },
                ))
                .in_current_span()
                .await?
                .tokenized_vault_positions;

            last_id = if initial_positions.len() < self.page_size {
                Bytes::new()
            } else {
                initial_positions.last().unwrap().id.0.clone()
            };

            for initial_position in initial_positions.into_iter() {
                let tokenized_vault_id = initial_position.vault.id.0;
                positions.insert_tokenized_vault(TokenizedVaultPosition {
                    owner: initial_position.owner.0,
                    shares: initial_position.shares.0,
                    vault_id: tokenized_vault_id.0.into(),
                })?;
            }

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    pub async fn fetch_updates_in_range(
        &self,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<FullRangeAmmPoolUpdateEvent>>> {
        if to <= from {
            return Err(anyhow::anyhow!(
                "Invalid range given: to ({to}) is before or same as from ({from})"
            ));
        }

        let page_size = self.page_size / 3;

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let mut last_liquidity_change_id = Bytes::new();
        let mut last_liquidity_transfer_id = Bytes::new();
        let mut last_tokenized_vault_position_change_id = Bytes::new();
        let mut last_tokenized_vault_position_transfer_id = Bytes::new();

        let mut updates = vec![];
        loop {
            let response = self
                .client
                .query(EventsInRangeQuery::build(EventsInRangeVariables {
                    from,
                    to,
                    page_size: page_size as i32,
                    last_liquidity_change_id: Some(last_liquidity_change_id.clone().into()),
                    last_liquidity_transfer_id: Some(last_liquidity_transfer_id.clone().into()),
                    last_tokenized_vault_position_change_id: Some(
                        last_tokenized_vault_position_change_id.clone().into(),
                    ),
                    last_tokenized_vault_position_transfer_id: Some(
                        last_tokenized_vault_position_transfer_id.clone().into(),
                    ),
                }))
                .in_current_span()
                .await?;

            if let Some(last) = response.liquidity_changes.last() {
                last_liquidity_change_id = last.id.0.clone();
            }
            if let Some(last) = response.liquidity_transfers.last() {
                last_liquidity_transfer_id = last.id.0.clone();
            }
            if let Some(last) = response.tokenized_vault_position_changes.last() {
                last_tokenized_vault_position_change_id = last.id.0.clone();
            }
            if let Some(last) = response.tokenized_vault_position_transfers.last() {
                last_tokenized_vault_position_transfer_id = last.id.0.clone();
            }

            let should_break = response.liquidity_changes.len() < page_size
                && response.liquidity_transfers.len() < page_size
                && response.tokenized_vault_position_changes.len() < page_size
                && response.tokenized_vault_position_transfers.len() < page_size;

            for liquidity_change in response.liquidity_changes.into_iter() {
                updates.push(SortableUpdate {
                    id: liquidity_change.id.0,
                    update: Update {
                        timestamp: u256_to_naive_date_time(liquidity_change.timestamp.0)?,
                        event: FullRangeAmmPoolUpdateEvent::LiquidityChange {
                            position_id: liquidity_change.owner.0.0.into(),
                            owner: liquidity_change.owner.0,
                            delta: liquidity_change.scaled_usd_value_delta.0,
                            tokenized_vault_id: liquidity_change.tokenized_vault_id.map(|id| id.0),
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
                            amount: liquidity_transfer.scaled_usd_value.0,
                        },
                    },
                });
            }

            for tokenized_vault_position_change in
                response.tokenized_vault_position_changes.into_iter()
            {
                updates.push(SortableUpdate {
                    id: tokenized_vault_position_change.id.0,
                    update: Update {
                        timestamp: u256_to_naive_date_time(
                            tokenized_vault_position_change.timestamp.0,
                        )?,
                        event: FullRangeAmmPoolUpdateEvent::TokenizedVaultLiquidityChange {
                            vault_id: tokenized_vault_position_change.tokenized_vault_id.0,
                            owner: tokenized_vault_position_change.owner.0,
                            delta: tokenized_vault_position_change.delta.0,
                        },
                    },
                });
            }

            for tokenized_vault_position_transfer in
                response.tokenized_vault_position_transfers.into_iter()
            {
                updates.push(SortableUpdate {
                    id: tokenized_vault_position_transfer.id.0,
                    update: Update {
                        timestamp: u256_to_naive_date_time(
                            tokenized_vault_position_transfer.timestamp.0,
                        )?,
                        event: FullRangeAmmPoolUpdateEvent::TokenizedVaultLiquidityTransfer {
                            vault_id: tokenized_vault_position_transfer.tokenized_vault_id.0,
                            owner: tokenized_vault_position_transfer.from.0,
                            to: tokenized_vault_position_transfer.to.0,
                            amount: tokenized_vault_position_transfer.amount.0,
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

    pub async fn fetch_collaterals(
        &self,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, PartiallyResolvedGmxV1Collateral>> {
        let mut collaterals = HashMap::new();
        let mut last_id = Address::ZERO;

        let id_in: Vec<SerdeAddress> = addresses.into_iter().map(SerdeAddress).collect();

        loop {
            let subgraph_collaterals = if id_in.is_empty() {
                self.client
                    .query(CollateralsQuery::build(CollateralsQueryVariables {
                        page_size: Some(self.page_size as i32),
                        last_id: Some(last_id.into()),
                    }))
                    .await?
                    .collaterals
            } else {
                self.client
                    .query(CollateralsByAddressQuery::build(
                        CollateralsByAddressQueryVariables {
                            page_size: Some(self.page_size as i32),
                            last_id: Some(last_id.into()),
                            id_in: Some(id_in.clone()),
                        },
                    ))
                    .await?
                    .collaterals
            };

            last_id = if subgraph_collaterals.len() < self.page_size {
                Address::ZERO
            } else {
                subgraph_collaterals.last().unwrap().id.0
            };

            for subgraph_collateral in subgraph_collaterals.into_iter() {
                collaterals.insert(
                    subgraph_collateral.id.0,
                    PartiallyResolvedGmxV1Collateral {
                        symbol: subgraph_collateral.symbol,
                        name: subgraph_collateral.name,
                        decimals: subgraph_collateral.decimals,
                        tvl: subgraph_collateral.tvl.0,
                        usd_tvl: format_units(subgraph_collateral.usd_tvl.0, 18)?.parse()?,
                    },
                );
            }

            if last_id == Address::ZERO {
                break;
            }
        }

        Ok(collaterals)
    }
}
