use std::collections::HashMap;

use alloy::{hex::ToHexExt, primitives::U256};
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    types::{
        address::Address,
        amm_pool_id::AmmPoolId,
        positions::TokenizedVaultPosition,
        serde::{SerdeI256, SerdeU256},
    },
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};
use tracing::Instrument;

use crate::{
    subgraphs::{
        PAGE_SIZE,
        client::{SubgraphClient, SubgraphClientError},
        steer_subgraph_schema as schema,
    },
    traits::{
        Update,
        alm::{AlmDataSource, TokenizedVaultUpdateEvent},
    },
    utils::SortableUpdate,
};

// positions at block query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "steer-alm-subgraph", graphql_type = "Vault")]
struct WrappedVaultId {
    id: cynic::Id,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "steer-alm-subgraph", graphql_type = "Depositor")]
struct SubgraphPosition {
    id: cynic::Id,
    account: String,
    shares: SerdeU256,
    vault: WrappedVaultId,
}

#[derive(QueryVariables, Debug)]
struct PositionsAtBlockVariables {
    block: i32,
    page_size: i32,
    pool: String,
    shares_gt: Option<SerdeU256>,
    last_id: Option<cynic::Id>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "steer-alm-subgraph",
    graphql_type = "Query",
    variables = "PositionsAtBlockVariables"
)]
struct PositionsAtBlockQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { vault_: { pool: $pool }, id_gt: $last_id, shares_gt: $shares_gt }
    )]
    depositors: Vec<SubgraphPosition>,
}

// updates in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "steer-alm-subgraph", graphql_type = "VaultDeposit")]
struct DepositEvent {
    id: cynic::Id,
    sender: String,
    shares: SerdeI256,
    #[cynic(rename = "timeStamp")]
    timestamp: SerdeU256,
    vault: WrappedVaultId,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "steer-alm-subgraph", graphql_type = "VaultWithdraw")]
struct WithdrawEvent {
    id: cynic::Id,
    sender: String,
    shares: SerdeI256,
    #[cynic(rename = "timeStamp")]
    timestamp: SerdeU256,
    vault: WrappedVaultId,
}

#[derive(QueryVariables, Debug)]
struct EventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: String,
    last_deposit_id: Option<cynic::Id>,
    last_withdraw_id: Option<cynic::Id>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "steer-alm-subgraph",
    graphql_type = "Query",
    variables = "EventsInRangeVariables"
)]
struct EventsInRangeQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_deposit_id,
            vault_: { pool: $pool },
            timeStamp_gt: $from,
            timeStamp_lte: $to
        }
    )]
    vault_deposits: Vec<DepositEvent>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_withdraw_id,
            vault_: { pool: $pool },
            timeStamp_gt: $from,
            timeStamp_lte: $to
        }
    )]
    vault_withdraws: Vec<WithdrawEvent>,
}

pub struct SteerSubgraphClient {
    client: SubgraphClient,
}

impl SteerSubgraphClient {
    pub fn new(url: String) -> Result<Self, SubgraphClientError> {
        Ok(Self {
            client: SubgraphClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl AlmDataSource for SteerSubgraphClient {
    async fn fetch_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<HashMap<Address, TokenizedVaultPosition>> {
        let mut last_id: cynic::Id = "".into();
        let mut positions = HashMap::new();

        loop {
            let subgraph_positions = self
                .client
                .query(PositionsAtBlockQuery::build(PositionsAtBlockVariables {
                    block: block_number as i32,
                    page_size: PAGE_SIZE as i32,
                    pool: pool_id.encode_hex_with_prefix(),
                    last_id: Some(last_id.clone()),
                    shares_gt: Some(U256::ZERO.into()),
                }))
                .in_current_span()
                .await?
                .depositors;

            last_id = if subgraph_positions.len() < PAGE_SIZE {
                "".into()
            } else {
                subgraph_positions.last().unwrap().id.clone()
            };

            for subgraph_position in subgraph_positions.into_iter() {
                let vault_id: Address = subgraph_position.vault.id.inner().parse()?;

                positions.insert(
                    vault_id,
                    TokenizedVaultPosition {
                        owner: subgraph_position.account.parse()?,
                        shares: subgraph_position.shares.0,
                        vault_id: vault_id.into(),
                    },
                );
            }

            if last_id.inner().is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    async fn fetch_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<SortableUpdate<Update<TokenizedVaultUpdateEvent>>>> {
        if to <= from {
            anyhow::bail!("Invalid range given: to ({to}) is befor or same of from ({from})");
        }

        let mut updates = vec![];

        let page_size = PAGE_SIZE / 2;

        let from = Some(SerdeU256(naive_date_time_to_u256(from)));
        let to = Some(SerdeU256(naive_date_time_to_u256(to)));

        let mut last_deposit_id: cynic::Id = "".into();
        let mut last_withdraw_id: cynic::Id = "".into();

        loop {
            let response = self
                .client
                .query(EventsInRangeQuery::build(EventsInRangeVariables {
                    from,
                    to,
                    page_size: page_size as i32,
                    pool: pool_id.encode_hex_with_prefix(),
                    last_deposit_id: Some(last_deposit_id.clone().into()),
                    last_withdraw_id: Some(last_withdraw_id.clone().into()),
                }))
                .in_current_span()
                .await?;

            if let Some(last) = response.vault_deposits.last() {
                last_deposit_id = last.id.clone();
            }
            if let Some(last) = response.vault_withdraws.last() {
                last_withdraw_id = last.id.clone();
            }

            let should_break = response.vault_deposits.len() < page_size
                && response.vault_withdraws.len() < page_size;

            for change in response.vault_deposits.into_iter() {
                updates.push(SortableUpdate::new(
                    change.id.inner().parse()?,
                    Update {
                        timestamp: u256_to_naive_date_time(change.timestamp.0)?,
                        event: TokenizedVaultUpdateEvent::LiquidityChange {
                            vault_id: change.vault.id.inner().parse()?,
                            owner: change.sender.parse()?,
                            delta: change.shares.0,
                        },
                    },
                )?);
            }

            for change in response.vault_withdraws.into_iter() {
                updates.push(SortableUpdate::new(
                    change.id.inner().parse()?,
                    Update {
                        timestamp: u256_to_naive_date_time(change.timestamp.0)?,
                        event: TokenizedVaultUpdateEvent::LiquidityChange {
                            vault_id: change.vault.id.inner().parse()?,
                            owner: change.sender.parse()?,
                            delta: -change.shares.0,
                        },
                    },
                )?);
            }

            if should_break {
                break;
            }
        }

        updates.sort_by_key(|update| update.id);

        Ok(updates)
    }
}
