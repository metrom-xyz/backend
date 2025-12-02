use std::{cmp::Ordering, collections::HashMap};

use alloy::{
    hex::ToHexExt,
    primitives::{Bytes, I256, U256},
};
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

use crate::{
    clients::gql::{GqlClient, GqlClientError},
    gql::{PAGE_SIZE, steer_subgraph_schema as schema, utils::check_subgraph_ready},
    traits::{
        DataSource, Update,
        tokenized_vault::{TokenizedVaultDataSource, TokenizedVaultUpdateEvent},
    },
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
    client: GqlClient,
}

impl SteerSubgraphClient {
    pub fn new(url: String) -> Result<Self, GqlClientError> {
        Ok(Self {
            client: GqlClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for SteerSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

#[async_trait::async_trait]
impl TokenizedVaultDataSource for SteerSubgraphClient {
    async fn fetch_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<HashMap<Bytes, Vec<TokenizedVaultPosition>>> {
        let mut last_id: cynic::Id = "".into();
        let mut positions: HashMap<Bytes, Vec<TokenizedVaultPosition>> = HashMap::new();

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
                .await?
                .depositors;

            last_id = if subgraph_positions.len() < PAGE_SIZE {
                "".into()
            } else {
                subgraph_positions.last().unwrap().id.clone()
            };

            for subgraph_position in subgraph_positions.into_iter() {
                let vault_id: Bytes = subgraph_position.vault.id.inner().parse()?;

                positions
                    .entry(vault_id.clone())
                    .or_default()
                    .push(TokenizedVaultPosition {
                        owner: subgraph_position.account.parse()?,
                        shares: subgraph_position.shares.0,
                        vault_id,
                    });
            }

            if last_id.inner().is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    fn supports_fetch_concentrated_updates_in_range(&self) -> bool {
        true
    }

    async fn fetch_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<TokenizedVaultUpdateEvent>>> {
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
                    last_deposit_id: Some(last_deposit_id.clone()),
                    last_withdraw_id: Some(last_withdraw_id.clone()),
                }))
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
                updates.push(Update {
                    // We don't really care about the id here, as we sort using other data
                    id: Bytes::new(),
                    timestamp: u256_to_naive_date_time(change.timestamp.0)?,
                    event: TokenizedVaultUpdateEvent::LiquidityChange {
                        vault_id: change.vault.id.inner().parse()?,
                        owner: change.sender.parse()?,
                        delta: change.shares.0,
                    },
                });
            }

            for change in response.vault_withdraws.into_iter() {
                updates.push(Update {
                    // We don't really care about the id here, as we sort using other data
                    id: Bytes::new(),
                    timestamp: u256_to_naive_date_time(change.timestamp.0)?,
                    event: TokenizedVaultUpdateEvent::LiquidityChange {
                        vault_id: change.vault.id.inner().parse()?,
                        owner: change.sender.parse()?,
                        delta: -change.shares.0,
                    },
                });
            }

            if should_break {
                break;
            }
        }

        updates.sort_by(|a, b| sort_events(a, b));

        Ok(updates)
    }
}

fn sort_events(
    a: &Update<TokenizedVaultUpdateEvent>,
    b: &Update<TokenizedVaultUpdateEvent>,
) -> Ordering {
    // 1. Sort by timestamp asc
    match a.timestamp.cmp(&b.timestamp) {
        Ordering::Equal => {}
        other => return other,
    }

    // If different owners, stop here: order doesn't really matter
    // further for same timestamp events
    let owner_a = event_owner(&a.event);
    let owner_b = event_owner(&b.event);
    if owner_a != owner_b {
        return Ordering::Equal;
    }

    // owner_a and owner_b are the same here, let's make it clearer
    let owner = owner_a;

    // 2. Determine priority for same owner & same timestamp
    // (mints and transfer INTO an account will appear first)
    priority(&a.event, owner).cmp(&priority(&b.event, owner))
}

fn priority(event: &TokenizedVaultUpdateEvent, owner: Address) -> i8 {
    match event {
        TokenizedVaultUpdateEvent::LiquidityChange { delta, .. } => {
            if *delta > I256::ZERO { 0 } else { 1 } // mint first, burn second
        }
        TokenizedVaultUpdateEvent::LiquidityTransfer { to, .. } => {
            if *to == owner {
                0 // transfer INTO owner (highest priority)
            } else {
                1 // transfer OUT
            }
        }
    }
}

fn event_owner(event: &TokenizedVaultUpdateEvent) -> Address {
    match event {
        TokenizedVaultUpdateEvent::LiquidityChange { owner, .. } => *owner,
        TokenizedVaultUpdateEvent::LiquidityTransfer { owner, .. } => *owner,
    }
}
