use std::collections::HashMap;

use alloy::primitives::{Bytes, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    types::{
        amm_pool_id::AmmPoolId,
        positions::TokenizedVaultPosition,
        serde::{SerdeAddress, SerdeAmmPoolId, SerdeBytes, SerdeI256, SerdeU256},
    },
    utils::{naive_date_time_to_u256, u256_to_naive_date_time},
};

use crate::{
    clients::gql::{GqlClient, GqlClientError},
    gql::{PAGE_SIZE, ichi_subgraph_schema as schema, utils::check_subgraph_ready},
    traits::{
        DataSource, Update,
        tokenized_vault::{TokenizedVaultDataSource, TokenizedVaultUpdateEvent},
    },
    utils::sort_updates_by_id_asc,
};

// positions at block query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "ichi-alm-subgraph", graphql_type = "Vault")]
struct WrappedVaultId {
    id: SerdeBytes,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "ichi-alm-subgraph", graphql_type = "Position")]
struct SubgraphPosition {
    id: SerdeBytes,
    owner: SerdeAddress,
    liquidity: SerdeU256,
    vault: WrappedVaultId,
}

#[derive(QueryVariables, Debug)]
struct PositionsAtBlockVariables {
    block: i32,
    page_size: i32,
    pool: Option<SerdeAmmPoolId>,
    liquidity_gt: Option<SerdeU256>,
    last_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "ichi-alm-subgraph",
    graphql_type = "Query",
    variables = "PositionsAtBlockVariables"
)]
struct PositionsAtBlockQuery {
    #[arguments(
        block: { number: $block },
        first: $page_size,
        where: { vault_: { pool: $pool }, id_gt: $last_id, liquidity_gt: $liquidity_gt }
    )]
    positions: Vec<SubgraphPosition>,
}

// updates in range query struct

#[derive(QueryFragment, Debug)]
#[cynic(schema = "ichi-alm-subgraph", graphql_type = "Position")]
struct WrappedPositionOwner {
    owner: SerdeAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "ichi-alm-subgraph", graphql_type = "LiquidityChange")]
struct SugbraphLiquidityChange {
    id: SerdeBytes,
    timestamp: SerdeU256,
    delta: SerdeI256,
    position: WrappedPositionOwner,
    vault: WrappedVaultId,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "ichi-alm-subgraph", graphql_type = "LiquidityTransfer")]
struct SugbraphLiquidityTransfer {
    id: SerdeBytes,
    timestamp: SerdeU256,
    from: SerdeAddress,
    to: SerdeAddress,
    amount: SerdeU256,
    vault: WrappedVaultId,
}

#[derive(QueryVariables, Debug)]
struct EventsInRangeVariables {
    from: Option<SerdeU256>,
    to: Option<SerdeU256>,
    page_size: i32,
    pool: Option<SerdeAmmPoolId>,
    last_liquidity_change_id: Option<SerdeBytes>,
    last_liquidity_transfer_id: Option<SerdeBytes>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "ichi-alm-subgraph",
    graphql_type = "Query",
    variables = "EventsInRangeVariables"
)]
struct EventsInRangeQuery {
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_change_id,
            vault_: { pool: $pool },
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    liquidity_changes: Vec<SugbraphLiquidityChange>,
    #[arguments(
        first: $page_size,
        where: {
            id_gt: $last_liquidity_transfer_id,
            vault_: { pool: $pool },
            timestamp_gt: $from,
            timestamp_lte: $to
        }
    )]
    liquidity_transfers: Vec<SugbraphLiquidityTransfer>,
}

pub struct IchiSubgraphClient {
    client: GqlClient,
}

impl IchiSubgraphClient {
    pub fn new(url: String) -> Result<Self, GqlClientError> {
        Ok(Self {
            client: GqlClient::new(url)?,
        })
    }
}

#[async_trait::async_trait]
impl DataSource for IchiSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

#[async_trait::async_trait]
impl TokenizedVaultDataSource for IchiSubgraphClient {
    async fn fetch_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<HashMap<Bytes, Vec<TokenizedVaultPosition>>> {
        let mut last_id: Bytes = Bytes::new();
        let mut positions: HashMap<Bytes, Vec<TokenizedVaultPosition>> = HashMap::new();

        loop {
            let subgraph_positions = self
                .client
                .query(PositionsAtBlockQuery::build(PositionsAtBlockVariables {
                    block: block_number as i32,
                    page_size: PAGE_SIZE as i32,
                    pool: Some(pool_id.into()),
                    last_id: Some(last_id.into()),
                    liquidity_gt: Some(U256::ZERO.into()),
                }))
                .await?
                .positions;

            last_id = if subgraph_positions.len() < PAGE_SIZE {
                "".into()
            } else {
                subgraph_positions.last().unwrap().id.0.clone()
            };

            for subgraph_position in subgraph_positions.into_iter() {
                let vault_id: Bytes = subgraph_position.vault.id.0;

                positions
                    .entry(vault_id.clone())
                    .or_default()
                    .push(TokenizedVaultPosition {
                        owner: subgraph_position.owner.0,
                        shares: subgraph_position.liquidity.0,
                        vault_id,
                    });
            }

            if last_id.is_empty() {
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

        let mut last_liquidity_change_id: Bytes = Bytes::new();
        let mut last_liquidity_transfer_id: Bytes = Bytes::new();

        loop {
            let response = self
                .client
                .query(EventsInRangeQuery::build(EventsInRangeVariables {
                    from,
                    to,
                    page_size: page_size as i32,
                    pool: Some(pool_id.into()),
                    last_liquidity_change_id: Some(last_liquidity_change_id.clone().into()),
                    last_liquidity_transfer_id: Some(last_liquidity_transfer_id.clone().into()),
                }))
                .await?;

            if let Some(last) = response.liquidity_changes.last() {
                last_liquidity_change_id = last.id.0.clone();
            }
            if let Some(last) = response.liquidity_transfers.last() {
                last_liquidity_transfer_id = last.id.0.clone();
            }

            let should_break = response.liquidity_changes.len() < page_size
                && response.liquidity_transfers.len() < page_size;

            for change in response.liquidity_changes.into_iter() {
                updates.push(Update {
                    id: change.id.0,
                    timestamp: u256_to_naive_date_time(change.timestamp.0)?,
                    event: TokenizedVaultUpdateEvent::LiquidityChange {
                        vault_id: change.vault.id.0,
                        owner: change.position.owner.0,
                        delta: change.delta.0,
                    },
                });
            }

            for change in response.liquidity_transfers.into_iter() {
                updates.push(Update {
                    id: change.id.0,
                    timestamp: u256_to_naive_date_time(change.timestamp.0)?,
                    event: TokenizedVaultUpdateEvent::LiquidityTransfer {
                        vault_id: change.vault.id.0,
                        owner: change.from.0,
                        to: change.to.0,
                        amount: change.amount.0.try_into().with_context(|| {
                            format!(
                                "Could not convert liquidity transfer amount {} to I256",
                                change.amount.0
                            )
                        })?,
                    },
                });
            }

            if should_break {
                break;
            }
        }

        Ok(sort_updates_by_id_asc(updates)?)
    }
}

#[cfg(test)]
mod test {
    use super::*;

    use alloy::primitives::I256;
    use chrono::Utc;
    use metrom_commons::types::address::Address;
    use serde_json::json;
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};

    use crate::{
        gql::alms::ichi::IchiSubgraphClient, traits::tokenized_vault::TokenizedVaultDataSource,
    };

    #[tokio::test]
    pub async fn test_events_sorting() {
        let mock_server = MockServer::start().await;

        // in the following response we don't care about the transaction timestamp,
        // since the ordering is exclusively done by event id
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!(
                {
                    "data": {
                        "liquidityChanges": [
                            {
                                "id": "0x01e9a21700000001b4",
                                "timestamp": "1750966545",
                                "delta": "-101000000000",
                                "position": {
                                    "owner": "0x9a0ebec47c85fd30f1fdc90f57d2b178e84dc8d8"
                                },
                                "vault": {
                                    "id": "0x91eb3c5928a08b9ada859c447f7cc0ffdd7ef097"
                                }
                            },
                            {
                                "id": "0x01e9a2f0000000051f",
                                "timestamp": "1750966979",
                                "delta": "-109726209000",
                                "position": {
                                    "owner": "0x9a0ebec47c85fd30f1fdc90f57d2b178e84dc8d8"
                                },
                                "vault": {
                                    "id": "0x91eb3c5928a08b9ada859c447f7cc0ffdd7ef097"
                                }
                            }
                        ],
                        "liquidityTransfers": [
                            {
                                "id": "0x01e9a21700000001b2",
                                "timestamp": "1750966545",
                                "from": "0x084dcceeee686bd43be07cf80f97661b4f87c7fd",
                                "to": "0x9a0ebec47c85fd30f1fdc90f57d2b178e84dc8d8",
                                "amount": "101000000000",
                                "vault": {
                                    "id": "0x91eb3c5928a08b9ada859c447f7cc0ffdd7ef097"
                                }
                            },
                            {
                                "id": "0x01e9a2f0000000051d",
                                "timestamp": "1750966979",
                                "from": "0xe9a10c89ff2d1529d84d34365f7b1c4ae5ef6f50",
                                "to": "0x9a0ebec47c85fd30f1fdc90f57d2b178e84dc8d8",
                                "amount": "109726209000",
                                "vault": {
                                    "id": "0x91eb3c5928a08b9ada859c447f7cc0ffdd7ef097"
                                }
                            }
                        ]
                    }
                }
            )))
            .up_to_n_times(1)
            .mount(&mock_server)
            .await;

        let updates = IchiSubgraphClient::new(mock_server.uri())
            .unwrap()
            .fetch_updates_in_range(
                Address::random().into(),
                Utc::now().naive_utc(),
                Utc::now().naive_utc(),
            )
            .await
            .unwrap();

        assert_eq!(updates.len(), 4);

        let mut updates = updates.into_iter();
        assert!(matches!(
            updates.next().unwrap().event,
            TokenizedVaultUpdateEvent::LiquidityTransfer { vault_id, owner, to, amount }
                if vault_id == "0x91eb3c5928a08b9ada859c447f7cc0ffdd7ef097".parse::<Bytes>().unwrap() &&
                    owner == "0x084dcceeee686bd43be07cf80f97661b4f87c7fd".parse::<Address>().unwrap() &&
                    to == "0x9a0ebec47c85fd30f1fdc90f57d2b178e84dc8d8".parse::<Address>().unwrap() &&
                    amount == "101000000000".parse::<I256>().unwrap()

        ));
        assert!(matches!(
            updates.next().unwrap().event,
            TokenizedVaultUpdateEvent::LiquidityChange { vault_id, owner, delta }
                if vault_id == "0x91eb3c5928a08b9ada859c447f7cc0ffdd7ef097".parse::<Bytes>().unwrap() &&
                    owner == "0x9a0ebec47c85fd30f1fdc90f57d2b178e84dc8d8".parse::<Address>().unwrap() &&
                    delta == "-101000000000".parse::<I256>().unwrap()

        ));
        assert!(matches!(
            updates.next().unwrap().event,
            TokenizedVaultUpdateEvent::LiquidityTransfer { vault_id, owner, to, amount }
                if vault_id == "0x91eb3c5928a08b9ada859c447f7cc0ffdd7ef097".parse::<Bytes>().unwrap() &&
                    owner == "0xe9a10c89ff2d1529d84d34365f7b1c4ae5ef6f50".parse::<Address>().unwrap() &&
                    to == "0x9a0ebec47c85fd30f1fdc90f57d2b178e84dc8d8".parse::<Address>().unwrap() &&
                    amount == "109726209000".parse::<I256>().unwrap()

        ));
        assert!(matches!(
            updates.next().unwrap().event,
            TokenizedVaultUpdateEvent::LiquidityChange { vault_id, owner, delta }
                if vault_id == "0x91eb3c5928a08b9ada859c447f7cc0ffdd7ef097".parse::<Bytes>().unwrap() &&
                    owner == "0x9a0ebec47c85fd30f1fdc90f57d2b178e84dc8d8".parse::<Address>().unwrap() &&
                    delta == "-109726209000".parse::<I256>().unwrap()

        ));
    }

    #[tokio::test]
    pub async fn test_fetch_positions_at_block() {
        let mock_server = MockServer::start().await;

        // we return 2 vaults here, the first with only one position, the second with 2
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!(
                {
                    "data": {
                        "positions": [
                            {
                                "id": "0x01",
                                "owner": "0x0000000000000000000000000000000000000001",
                                "liquidity": "1000",
                                "vault": {
                                    "id": "0x1000000000000000000000000000000000000000"
                                }
                            },
                            {
                                "id": "0x02",
                                "owner": "0x0000000000000000000000000000000000000002",
                                "liquidity": "2000",
                                "vault": {
                                    "id": "0x2000000000000000000000000000000000000000"
                                }
                            },
                            {
                                "id": "0x03",
                                "owner": "0x0000000000000000000000000000000000000003",
                                "liquidity": "3000",
                                "vault": {
                                    "id": "0x2000000000000000000000000000000000000000"
                                }
                            }
                        ]
                    }
                }
            )))
            .up_to_n_times(1)
            .mount(&mock_server)
            .await;

        let mut vault_positions = IchiSubgraphClient::new(mock_server.uri())
            .unwrap()
            .fetch_positions_at_block(1, Address::random().into())
            .await
            .unwrap();
        assert_eq!(vault_positions.len(), 2);

        let mut positions = vault_positions
            .remove(
                &"0x1000000000000000000000000000000000000000"
                    .parse::<Bytes>()
                    .unwrap(),
            )
            .unwrap()
            .into_iter();
        assert_eq!(positions.len(), 1);

        assert_eq!(
            positions.next().unwrap(),
            TokenizedVaultPosition {
                owner: "0x0000000000000000000000000000000000000001"
                    .parse::<Address>()
                    .unwrap(),
                shares: "1000".parse::<U256>().unwrap(),
                vault_id: "0x1000000000000000000000000000000000000000"
                    .parse::<Bytes>()
                    .unwrap()
            }
        );

        let mut positions = vault_positions
            .remove(
                &"0x2000000000000000000000000000000000000000"
                    .parse::<Bytes>()
                    .unwrap(),
            )
            .unwrap()
            .into_iter();
        assert_eq!(positions.len(), 2);

        assert_eq!(
            positions.next().unwrap(),
            TokenizedVaultPosition {
                owner: "0x0000000000000000000000000000000000000002"
                    .parse::<Address>()
                    .unwrap(),
                shares: "2000".parse::<U256>().unwrap(),
                vault_id: "0x2000000000000000000000000000000000000000"
                    .parse::<Bytes>()
                    .unwrap()
            }
        );

        assert_eq!(
            positions.next().unwrap(),
            TokenizedVaultPosition {
                owner: "0x0000000000000000000000000000000000000003"
                    .parse::<Address>()
                    .unwrap(),
                shares: "3000".parse::<U256>().unwrap(),
                vault_id: "0x2000000000000000000000000000000000000000"
                    .parse::<Bytes>()
                    .unwrap()
            }
        );
    }
}
