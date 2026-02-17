use std::collections::{HashMap, HashSet};

use alloy::{
    hex::ToHexExt,
    primitives::{Bytes, U256},
};
use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use metrom_commons::{
    constants::U256_RAY,
    types::{
        address::Address,
        positions::{BaseWeightedPosition, BaseWeightedPositions},
        serde::{SerdeAddress, SerdeBytes, SerdeU256},
    },
};

use crate::{
    GqlClient, GqlClientError,
    gql::{PAGE_SIZE, aave_v3_subgraph_schema as schema, utils::check_subgraph_ready},
    humanize_u256,
    traits::{
        DataSource, Update,
        aave_v3::{AaaveV3NetPosition, AaveV3Collateral, AaveV3DataSource, AaveV3UpdateEvent},
    },
};

// positions query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "aave-v3-subgraph", graphql_type = "Reserve")]
struct PositionReserveData {
    address: SerdeAddress,
    decimals: i32,
    liquidity_index: SerdeU256,
    variable_borrow_index: SerdeU256,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "aave-v3-subgraph", graphql_type = "Position")]
struct Position {
    id: SerdeBytes,
    owner: SerdeAddress,
    reserve: PositionReserveData,
    scaled_supply: SerdeU256,
    scaled_variable_debt: SerdeU256,
    stable_debt: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct SupplyPositionsVariables {
    page_size: i32,
    last_id: Option<SerdeBytes>,
    pool: String,
    collaterals: Option<Vec<SerdeBytes>>,
    scaled_supply_gt: Option<SerdeU256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "aave-v3-subgraph",
    graphql_type = "Query",
    variables = "SupplyPositionsVariables"
)]
struct SupplyPositionsQuery {
    #[arguments(
        where: {
            id_gt: $last_id,
            pool: $pool,
            reserve_: { address_in: $collaterals },
            scaledSupply_gt: $scaled_supply_gt
        }
    )]
    positions: Vec<Position>,
}

#[derive(QueryVariables, Debug)]
struct DebtPositionsVariables {
    page_size: i32,
    last_id: Option<SerdeBytes>,
    pool: String,
    collaterals: Option<Vec<SerdeBytes>>,
    debt_gt: Option<SerdeU256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "aave-v3-subgraph",
    graphql_type = "Query",
    variables = "DebtPositionsVariables"
)]
struct DebtPositionsQuery {
    #[arguments(
        where: {
            and: [
                { id_gt: $last_id, },
                { pool: $pool },
                { reserve_: { address_in: $collaterals } },
                {
                    or: [
                        { scaledVariableDebt_gt: $debt_gt },
                        { stableDebt_gt: $debt_gt },
                    ]
                }
            ]
        }
    )]
    positions: Vec<Position>,
}

#[derive(QueryVariables, Debug)]
struct SupplyPositionsAtBlockVariables {
    block: i32,
    page_size: i32,
    last_id: Option<SerdeBytes>,
    pool: String,
    collaterals: Option<Vec<SerdeBytes>>,
    scaled_supply_gt: Option<SerdeU256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "aave-v3-subgraph",
    graphql_type = "Query",
    variables = "SupplyPositionsAtBlockVariables"
)]
struct SupplyPositionsAtBlockQuery {
    #[arguments(
        block: { number: $block },
        where: {
            id_gt: $last_id,
            pool: $pool,
            reserve_: { address_in: $collaterals },
            scaledSupply_gt: $scaled_supply_gt
        }
    )]
    positions: Vec<Position>,
}

#[derive(QueryVariables, Debug)]
struct DebtPositionsAtBlockVariables {
    block: i32,
    page_size: i32,
    last_id: Option<SerdeBytes>,
    pool: String,
    collaterals: Option<Vec<SerdeBytes>>,
    debt_gt: Option<SerdeU256>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "aave-v3-subgraph",
    graphql_type = "Query",
    variables = "DebtPositionsAtBlockVariables"
)]
struct DebtPositionsAtBlockQuery {
    #[arguments(
        block: { number: $block },
        where: {
            and: [
                { id_gt: $last_id, },
                { pool: $pool },
                { reserve_: { address_in: $collaterals } },
                {
                    or: [
                        { scaledVariableDebt_gt: $debt_gt },
                        { stableDebt_gt: $debt_gt },
                    ]
                }
            ]
        }
    )]
    positions: Vec<Position>,
}

// collaterals query structs

#[derive(QueryFragment, Debug)]
#[cynic(schema = "aave-v3-subgraph", graphql_type = "Reserve")]
struct Reserve {
    address: SerdeAddress,
    symbol: String,
    name: String,
    decimals: i32,
    liquidity_index: SerdeU256,
    variable_borrow_index: SerdeU256,
    scaled_supply: SerdeU256,
    scaled_variable_debt: SerdeU256,
    stable_debt: SerdeU256,
}

#[derive(QueryVariables, Debug)]
struct FilteredReservesVariables {
    pool: String,
    addresses_in: Option<Vec<SerdeBytes>>,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "aave-v3-subgraph",
    graphql_type = "Query",
    variables = "FilteredReservesVariables"
)]
struct FilteredReservesQuery {
    #[arguments(where: { pool: $pool, address_in: $addresses_in, active: true })]
    reserves: Vec<Reserve>,
}

#[derive(QueryVariables, Debug)]
struct AllReservesVariables {
    pool: String,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "aave-v3-subgraph",
    graphql_type = "Query",
    variables = "AllReservesVariables"
)]
struct AllReservesQuery {
    #[arguments(where: { pool: $pool, active: true })]
    reserves: Vec<Reserve>,
}

pub struct AaveV3SubgraphClient {
    client: GqlClient,
}

#[async_trait::async_trait]
impl DataSource for AaveV3SubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        check_subgraph_ready(&self.client, timestamp).await
    }
}

impl AaveV3SubgraphClient {
    pub fn new(url: String) -> Result<Self, GqlClientError> {
        Ok(Self {
            client: GqlClient::new(url)?,
        })
    }

    async fn fetch_positions(
        &self,
        block_number: Option<i64>,
        market: Address,
        collaterals: Vec<Address>,
        debt: bool,
    ) -> anyhow::Result<Vec<Position>> {
        let collaterals: Vec<SerdeBytes> = collaterals
            .into_iter()
            .map(|collateral| SerdeBytes(collateral.into()))
            .collect();
        let mut last_id = Bytes::new();

        let mut positions = vec![];
        loop {
            positions.extend(if debt {
                if let Some(block_number) = block_number {
                    self.client
                        .query(DebtPositionsAtBlockQuery::build(
                            DebtPositionsAtBlockVariables {
                                block: block_number as i32,
                                page_size: PAGE_SIZE as i32,
                                last_id: Some(last_id.clone().into()),
                                pool: market.encode_hex_with_prefix(),
                                collaterals: Some(collaterals.clone()),
                                debt_gt: Some(U256::ZERO.into()),
                            },
                        ))
                        .await?
                        .positions
                } else {
                    self.client
                        .query(DebtPositionsQuery::build(DebtPositionsVariables {
                            page_size: PAGE_SIZE as i32,
                            last_id: Some(last_id.clone().into()),
                            pool: market.encode_hex_with_prefix(),
                            collaterals: Some(collaterals.clone()),
                            debt_gt: Some(U256::ZERO.into()),
                        }))
                        .await?
                        .positions
                }
            } else {
                if let Some(block_number) = block_number {
                    self.client
                        .query(SupplyPositionsAtBlockQuery::build(
                            SupplyPositionsAtBlockVariables {
                                block: block_number as i32,
                                page_size: PAGE_SIZE as i32,
                                last_id: Some(last_id.clone().into()),
                                pool: market.encode_hex_with_prefix(),
                                collaterals: Some(collaterals.clone()),
                                scaled_supply_gt: Some(U256::ZERO.into()),
                            },
                        ))
                        .await?
                        .positions
                } else {
                    self.client
                        .query(SupplyPositionsQuery::build(SupplyPositionsVariables {
                            page_size: PAGE_SIZE as i32,
                            last_id: Some(last_id.clone().into()),
                            pool: market.encode_hex_with_prefix(),
                            collaterals: Some(collaterals.clone()),
                            scaled_supply_gt: Some(U256::ZERO.into()),
                        }))
                        .await?
                        .positions
                }
            });

            last_id = if positions.len() < PAGE_SIZE {
                Bytes::new()
            } else {
                positions.last().unwrap().id.0.clone()
            };

            if last_id.is_empty() {
                break;
            }
        }

        Ok(positions)
    }

    async fn fetch_net_positions(
        &self,
        block_number: Option<i64>,
        market: Address,
        collateral: Address,
        blacklisted_cross_borrow_collaterals: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, AaaveV3NetPosition>> {
        let collateral_supply_positions = self
            .fetch_positions(block_number, market, vec![collateral], false)
            .await
            .context("Could not fetch supply positions for collateral {collateral}")?;
        let blacklisted_cross_borrow_collaterals_debt_positions = self
            .fetch_positions(
                block_number,
                market,
                blacklisted_cross_borrow_collaterals.into_iter().collect(),
                true,
            )
            .await
            .context("Could not fetch debt positions for blacklisted cross borrow collaterals")?;

        let mut positions: HashMap<Address, AaaveV3NetPosition> = HashMap::new();

        for supply_position in collateral_supply_positions {
            let position = positions.entry(supply_position.owner.0).or_default();

            let supply = supply_position.scaled_supply.0
                * supply_position.reserve.liquidity_index.0
                / U256_RAY;

            position.supply += humanize_u256(supply, supply_position.reserve.decimals as u8)
                .context("Could not humanize supplied amount")?;

            let debt = supply_position.scaled_variable_debt.0
                * supply_position.reserve.variable_borrow_index.0
                / U256_RAY;
            let debt = debt + supply_position.stable_debt.0;

            *position
                .debts
                .entry(supply_position.reserve.address.0)
                .or_default() += humanize_u256(debt, supply_position.reserve.decimals as u8)
                .context("Could not humanize debt amount")?;
        }

        for debt_position in blacklisted_cross_borrow_collaterals_debt_positions {
            let position = positions.entry(debt_position.owner.0).or_default();

            let debt = debt_position.scaled_variable_debt.0
                * debt_position.reserve.variable_borrow_index.0
                / U256_RAY;
            let debt = debt + debt_position.stable_debt.0;

            *position
                .debts
                .entry(debt_position.reserve.address.0)
                .or_default() += humanize_u256(debt, debt_position.reserve.decimals as u8)
                .context("Could not humanize debt amount")?;
        }

        Ok(positions)
    }
}

#[async_trait::async_trait]
impl AaveV3DataSource for AaveV3SubgraphClient {
    async fn fetch_supply_positions_at_block(
        &self,
        block_number: i64,
        market: Address,
        collateral: Address,
    ) -> anyhow::Result<BaseWeightedPositions> {
        Ok(subgraph_positions_to_base_weighted_positions(
            self.fetch_positions(Some(block_number), market, vec![collateral], false)
                .await?,
            false,
        ))
    }

    async fn fetch_debt_positions_at_block(
        &self,
        block_number: i64,
        market: Address,
        collateral: Address,
    ) -> anyhow::Result<BaseWeightedPositions> {
        Ok(subgraph_positions_to_base_weighted_positions(
            self.fetch_positions(Some(block_number), market, vec![collateral], true)
                .await?,
            true,
        ))
    }

    async fn fetch_net_positions_at_block(
        &self,
        block_number: i64,
        market: Address,
        collateral: Address,
        blacklisted_cross_borrow_collaterals: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, AaaveV3NetPosition>> {
        self.fetch_net_positions(
            Some(block_number),
            market,
            collateral,
            blacklisted_cross_borrow_collaterals,
        )
        .await
    }

    async fn fetch_collaterals(
        &self,
        market: Address,
        addresses: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, AaveV3Collateral>> {
        let subgraph_reserves = if addresses.is_empty() {
            self.client
                .query(AllReservesQuery::build(AllReservesVariables {
                    pool: market.encode_hex_with_prefix(),
                }))
                .await?
                .reserves
        } else {
            self.client
                .query(FilteredReservesQuery::build(FilteredReservesVariables {
                    pool: market.encode_hex_with_prefix(),
                    addresses_in: Some(
                        addresses
                            .into_iter()
                            .map(|address| SerdeBytes(address.into()))
                            .collect(),
                    ),
                }))
                .await?
                .reserves
        };

        let mut collaterals = HashMap::new();
        for subgraph_reserve in subgraph_reserves {
            let supply =
                subgraph_reserve.scaled_supply.0 * subgraph_reserve.liquidity_index.0 / U256_RAY;
            let debt = (subgraph_reserve.scaled_variable_debt.0
                * subgraph_reserve.variable_borrow_index.0
                / U256_RAY)
                + subgraph_reserve.stable_debt.0;

            collaterals.insert(
                subgraph_reserve.address.0,
                AaveV3Collateral {
                    name: subgraph_reserve.name,
                    symbol: subgraph_reserve.symbol,
                    decimals: subgraph_reserve.decimals,
                    supply,
                    debt,
                },
            );
        }

        Ok(collaterals)
    }

    async fn fetch_net_positions(
        &self,
        market: Address,
        collateral: Address,
        blacklisted_cross_borrow_collaterals: HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, AaaveV3NetPosition>> {
        self.fetch_net_positions(
            None,
            market,
            collateral,
            blacklisted_cross_borrow_collaterals,
        )
        .await
    }

    fn supports_fetch_updates_in_range(&self) -> bool {
        false
    }

    async fn fetch_supply_updates_in_range(
        &self,
        _: NaiveDateTime,
        _: NaiveDateTime,
        _: Address,
        _: Address,
    ) -> anyhow::Result<Vec<Update<AaveV3UpdateEvent>>> {
        anyhow::bail!("Aave v3 subgraph data source does not support realtime events processing")
    }

    async fn fetch_debt_updates_in_range(
        &self,
        _: NaiveDateTime,
        _: NaiveDateTime,
        _: Address,
        _: Address,
    ) -> anyhow::Result<Vec<Update<AaveV3UpdateEvent>>> {
        anyhow::bail!("Aave v3 subgraph data source does not support realtime events processing")
    }

    async fn fetch_updates_in_range(
        &self,
        _: NaiveDateTime,
        _: NaiveDateTime,
        _: Address,
        _: Address,
    ) -> anyhow::Result<Vec<Update<AaveV3UpdateEvent>>> {
        anyhow::bail!("Aave v3 subgraph data source does not support realtime events processing")
    }
}

fn subgraph_positions_to_base_weighted_positions(
    positions: Vec<Position>,
    debt: bool,
) -> BaseWeightedPositions {
    let mut base_weighted_positions = vec![];
    for position in positions {
        base_weighted_positions.push(BaseWeightedPosition::new_non_negative(
            position.id.0,
            position.owner.0,
            if debt {
                (position.scaled_variable_debt.0 * position.reserve.variable_borrow_index.0
                    / U256_RAY)
                    + position.stable_debt.0
            } else {
                position.scaled_supply.0 * position.reserve.liquidity_index.0 / U256_RAY
            },
            None,
        ));
    }
    base_weighted_positions.into()
}

#[cfg(test)]
mod test {
    use super::*;

    #[tokio::test]
    async fn test_aave_v3_fetch_net_positions() {
        let client = AaveV3SubgraphClient::new(
            "https://api.studio.thegraph.com/query/18031/metrom-ploutos-arbitrum/0.0.8".into(),
        )
        .unwrap();

        let mut blacklisted_cross_borrow_collaterals = HashSet::new();
        blacklisted_cross_borrow_collaterals.insert(
            "0xaf88d065e77c8cc2239327c5edb3a432268e5831"
                .parse()
                .unwrap(),
        );

        let positions = client
            .fetch_net_positions_at_block(
                431494408,
                "0xa4753a119b2272047bef65850898eb603283aae9"
                    .parse()
                    .unwrap(),
                "0x5979d7b546e38e414f7e9822514be443a4800529"
                    .parse()
                    .unwrap(),
                blacklisted_cross_borrow_collaterals,
            )
            .await
            .unwrap();

        println!("Positions amount: {}", positions.len());
    }
}
