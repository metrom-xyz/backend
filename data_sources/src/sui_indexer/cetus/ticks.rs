use alloy::{
    hex::ToHexExt,
    primitives::{I256, U256},
};
use anyhow::Context;
use cynic::{InlineFragments, QueryBuilder, QueryFragment, QueryVariables, impl_scalar};
use metrom_commons::{
    constants::U256_1_000_000,
    types::amm_pool_id::AmmPoolId,
    types::{address::Address, serde::SerdeU256},
};
use serde::{Deserialize, Serialize};

use crate::{
    clients::gql::GqlClient,
    sui_indexer::cetus::CetusSuiIndexerClient,
    traits::amm::ticks::{
        ActiveTick, ActiveTickAndLiquidityInRange, ConcentratedLiquidityPoolState,
        LiquidityInRange, Tick as RangeTick, TicksAmmDataSource,
    },
};

#[cynic::schema("sui")]
pub mod schema {}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct SuiAddress(pub String);
impl_scalar!(SuiAddress, schema::SuiAddress);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct I32 {
    pub bits: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct I128 {
    pub bits: SerdeU256,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PoolContents {
    pub liquidity: SerdeU256,
    pub current_tick_index: I32,
    pub tick_manager: TickManager,
}
impl_scalar!(PoolContents, schema::JSON);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TickManager {
    pub ticks: TickTable,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TickTable {
    pub id: Address,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct TickNode {
    pub value: Tick,
}
impl_scalar!(TickNode, schema::JSON);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Tick {
    pub index: I32,
    pub liquidity_net: I128,
}

#[derive(QueryVariables, Debug)]
pub struct PoolVariables {
    pub pool: SuiAddress,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "Query", variables = "PoolVariables")]
pub struct PoolQuery {
    #[arguments(address: $pool)]
    pub object: Option<PoolObject>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "Object")]
pub struct PoolObject {
    pub as_move_object: Option<PoolMoveObject>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "MoveObject")]
pub struct PoolMoveObject {
    pub contents: Option<PoolMoveValue>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "MoveValue")]
pub struct PoolMoveValue {
    pub json: Option<PoolContents>,
}

#[derive(QueryVariables, Debug)]
pub struct TicksVariables {
    pub skiplist: Option<SuiAddress>,
    pub cursor: Option<String>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "Query", variables = "TicksVariables")]
pub struct TicksQuery {
    #[arguments(address: $skiplist)]
    pub address: Option<TickTableAddress>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "Address", variables = "TicksVariables")]
pub struct TickTableAddress {
    #[arguments(first: 50, after: $cursor)]
    pub dynamic_fields: Option<DynamicFieldConnection>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui")]
pub struct DynamicFieldConnection {
    pub nodes: Vec<DynamicField>,
    pub page_info: PageInfo,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui")]
pub struct DynamicField {
    pub value: Option<DynamicFieldValue>,
}

#[derive(InlineFragments, Debug)]
#[cynic(schema = "sui", graphql_type = "DynamicFieldValue")]
pub enum DynamicFieldValue {
    MoveValue(TickMoveValue),
    #[cynic(fallback)]
    Unknown,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui", graphql_type = "MoveValue")]
pub struct TickMoveValue {
    pub json: Option<TickNode>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "sui")]
pub struct PageInfo {
    pub has_next_page: bool,
    pub end_cursor: Option<String>,
}

async fn fetch_pool_contents(gql: &GqlClient, pool_id: AmmPoolId) -> anyhow::Result<PoolContents> {
    gql.query(PoolQuery::build(PoolVariables {
        pool: SuiAddress(pool_id.encode_hex_with_prefix()),
    }))
    .await
    .with_context(|| format!("Could not fetch on-chain contents for pool {pool_id}"))?
    .object
    .and_then(|object| object.as_move_object)
    .and_then(|object| object.contents)
    .and_then(|contents| contents.json)
    .with_context(|| format!("No readable on-chain contents for pool {pool_id}"))
}

async fn fetch_active_tick(gql: &GqlClient, pool_id: AmmPoolId) -> anyhow::Result<ActiveTick> {
    let contents = fetch_pool_contents(gql, pool_id)
        .await
        .with_context(|| format!("Could not fetch active tick for pool {pool_id}"))?;
    Ok(ActiveTick {
        idx: contents.current_tick_index.bits as i32,
        liquidity: contents.liquidity.0,
    })
}

async fn fetch_ticks(
    gql: &GqlClient,
    pool_id: AmmPoolId,
    lower_idx: i32,
    upper_idx: i32,
) -> anyhow::Result<Vec<RangeTick>> {
    let contents = fetch_pool_contents(gql, pool_id)
        .await
        .with_context(|| format!("Could not fetch ticks in range for pool {pool_id}"))?;
    let skiplist = SuiAddress(contents.tick_manager.ticks.id.encode_hex_with_prefix());

    let mut ticks = vec![];
    let mut cursor = None;
    loop {
        let Some(connection) = gql
            .query(TicksQuery::build(TicksVariables {
                skiplist: Some(skiplist.clone()),
                cursor: cursor.clone(),
            }))
            .await
            .with_context(|| format!("Could not page tick dynamic fields for pool {pool_id}"))?
            .address
            .and_then(|address| address.dynamic_fields)
        else {
            break;
        };

        for node in connection.nodes {
            let Some(DynamicFieldValue::MoveValue(value)) = node.value else {
                continue;
            };
            let Some(tick) = value.json.map(|node| node.value) else {
                continue;
            };

            let idx = tick.index.bits as i32;
            if idx < lower_idx || idx > upper_idx {
                continue;
            }

            let liquidity_net = u128::try_from(tick.liquidity_net.bits.0).with_context(|| {
                format!(
                    "Tick {idx} liquidity_net {} out of u128 range for pool {pool_id}",
                    tick.liquidity_net.bits.0
                )
            })? as i128;

            ticks.push(RangeTick {
                idx,
                liquidity_net: I256::try_from(liquidity_net)?,
            });
        }

        if !connection.page_info.has_next_page {
            break;
        }
        cursor = connection.page_info.end_cursor;
        if cursor.is_none() {
            break;
        }
    }

    Ok(ticks)
}

#[async_trait::async_trait]
impl TicksAmmDataSource for CetusSuiIndexerClient {
    async fn fetch_pool_state_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityPoolState> {
        let row = self
            .pool
            .get()
            .await?
            .query_one(
                "SELECT tick, sqrt_price, snapshot_checkpoint
                FROM pools WHERE chain_id = $1 AND id = $2",
                &[&self.chain_id, &pool_id],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not fetch pool state for pool {pool_id} in chain {}",
                    self.chain_id
                )
            })?;

        let snapshot_checkpoint: i64 = row.try_get("snapshot_checkpoint")?;
        if block_number < snapshot_checkpoint {
            anyhow::bail!(
                "Requested block {block_number} for pool {pool_id} is before its snapshot checkpoint {snapshot_checkpoint}"
            );
        }

        // Cetus sqrt prices are Q64.64; the reward engine expects Q64.96.
        let snapshot_sqrt_price_x64: U256 = row.try_get("sqrt_price")?;
        let snapshot_tick: i32 = row.try_get("tick")?;
        let (tick, sqrt_price_x96) = self
            .pool_state_through(
                pool_id,
                block_number,
                snapshot_tick,
                snapshot_sqrt_price_x64,
            )
            .await?;

        Ok(ConcentratedLiquidityPoolState {
            tick,
            sqrt_price_x96,
        })
    }

    async fn fetch_pool_active_tick(&self, pool_id: AmmPoolId) -> anyhow::Result<ActiveTick> {
        fetch_active_tick(&self.gql, pool_id).await
    }

    async fn fetch_pool_ticks_in_range(
        &self,
        pool_id: AmmPoolId,
        lower_idx: i32,
        upper_idx: i32,
    ) -> anyhow::Result<Vec<RangeTick>> {
        fetch_ticks(&self.gql, pool_id, lower_idx, upper_idx).await
    }

    async fn fetch_active_tick_and_liquidity_in_range(
        &self,
        pool_id: AmmPoolId,
        lower_idx: i32,
        upper_idx: i32,
    ) -> anyhow::Result<ActiveTickAndLiquidityInRange> {
        let active_tick = self.fetch_pool_active_tick(pool_id).await?;

        let (lower_range_idx, upper_range_idx) = if active_tick.idx <= lower_idx {
            (active_tick.idx, upper_idx)
        } else if active_tick.idx >= upper_idx {
            (lower_idx, active_tick.idx)
        } else {
            (lower_idx, upper_idx)
        };

        let mut ticks_in_range = self
            .fetch_pool_ticks_in_range(pool_id, lower_range_idx, upper_range_idx)
            .await?;
        ticks_in_range.sort_by_key(|tick| tick.idx);

        let (lower_ticks, upper_ticks): (Vec<RangeTick>, Vec<RangeTick>) = ticks_in_range
            .into_iter()
            .filter(|tick| tick.idx != active_tick.idx)
            .partition(|tick| tick.idx < active_tick.idx);

        let mut liquidity_in_range = I256::ZERO;
        let mut previous_tick_active_liquidity: I256 = active_tick.liquidity.try_into()?;

        for tick in upper_ticks.into_iter() {
            let current_tick_active_liquidity = previous_tick_active_liquidity + tick.liquidity_net;
            liquidity_in_range += current_tick_active_liquidity;
            previous_tick_active_liquidity = current_tick_active_liquidity;
        }

        let mut previous_tick_active_liquidity: I256 = active_tick.liquidity.try_into()?;
        let mut previous_tick_liquidity_net = I256::ZERO;

        for tick in lower_ticks.into_iter().rev() {
            let current_tick_active_liquidity =
                previous_tick_active_liquidity - previous_tick_liquidity_net;
            liquidity_in_range += current_tick_active_liquidity;
            previous_tick_active_liquidity = current_tick_active_liquidity;
            previous_tick_liquidity_net = tick.liquidity_net;
        }

        let liquidity_in_range: U256 = liquidity_in_range.try_into()?;

        let original_range = (upper_idx - lower_idx) as f64;
        let new_range = (upper_range_idx - lower_range_idx) as f64;
        let scaling_factor: U256 = (original_range / new_range * 1_000_000.0)
            .trunc()
            .try_into()?;

        Ok(ActiveTickAndLiquidityInRange {
            active_tick,
            liquidity_in_range: LiquidityInRange {
                from: lower_idx,
                to: upper_idx,
                liquidity: liquidity_in_range * scaling_factor / U256_1_000_000,
            },
        })
    }
}

#[cfg(test)]
mod test {
    use std::str::FromStr;

    use alloy::primitives::B256;

    use super::*;

    const TESTNET_GRAPHQL_URL: &str = "https://graphql.testnet.sui.io/graphql";
    const TESTNET_POOL: &str =
        "0x1e8ade872bd43978dc2d4b35a9ddaf3ba3adc83df9e12f8c60ec116052f51cca";

    // Network test against live Sui testnet GraphQL. Verifies the active tick and
    // the initialized-tick set decode correctly via two CLMM invariants: net
    // liquidity across every tick sums to zero (each position is +L at its lower
    // tick and -L at its upper), and the pool's active liquidity equals the
    // cumulative net liquidity up to the current tick.
    #[tokio::test]
    async fn test_fetch_ticks_testnet() {
        let pool_id: AmmPoolId = B256::from_str(TESTNET_POOL).unwrap().into();
        let gql = GqlClient::new(TESTNET_GRAPHQL_URL).expect("could not build gql client");

        let active = fetch_active_tick(&gql, pool_id)
            .await
            .expect("could not fetch active tick");
        println!(
            "active tick idx={} liquidity={}",
            active.idx, active.liquidity
        );
        assert!(active.idx > -443636 && active.idx < 443636);

        let ticks = fetch_ticks(&gql, pool_id, -443636, 443636)
            .await
            .expect("could not fetch ticks in range");
        println!("fetched {} initialized ticks", ticks.len());
        assert!(!ticks.is_empty());

        let sum = ticks
            .iter()
            .fold(I256::ZERO, |acc, tick| acc + tick.liquidity_net);
        assert_eq!(
            sum,
            I256::ZERO,
            "net liquidity across all initialized ticks must sum to zero"
        );

        let cumulative = ticks
            .iter()
            .filter(|tick| tick.idx <= active.idx)
            .fold(I256::ZERO, |acc, tick| acc + tick.liquidity_net);
        let active_liquidity: I256 = active.liquidity.try_into().unwrap();
        assert_eq!(
            cumulative, active_liquidity,
            "active liquidity must equal cumulative net liquidity up to the current tick"
        );
    }
}
