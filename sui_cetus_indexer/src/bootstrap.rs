use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result};
use cynic::QueryBuilder;
use metrom_chain_adapter_client::{ChainAdapterClient, Token};
use metrom_commons::types::{address::Address, serde::SerdeU256};
use metrom_sui_indexer_sdk::graphql::SuiGraphqlClient;

use crate::{
    db::{PoolSnapshot, PositionSnapshot, TokenSnapshot},
    gql::{
        DynamicFieldValue, PoolQuery, PoolVariables, PositionsQuery, PositionsVariables, SuiAddress,
    },
    owners::resolve_position_owners,
};

pub async fn bootstrap_pool(
    graphql: &SuiGraphqlClient,
    chain_adapter: &ChainAdapterClient,
    farms_package: Address,
    pool: Address,
) -> Result<PoolSnapshot> {
    let pool_data = graphql
        .run(PoolQuery::build(PoolVariables {
            pool: SuiAddress(pool.to_string()),
        }))
        .await?;

    let snapshot_checkpoint = pool_data
        .checkpoint
        .with_context(|| format!("Pool {pool} snapshot has no checkpoint"))?
        .sequence_number as i64;
    let move_value = pool_data
        .object
        .and_then(|object| object.as_move_object)
        .and_then(|move_object| move_object.contents)
        .with_context(|| format!("Pool {pool} has no Move contents"))?;
    let contents = move_value
        .json
        .with_context(|| format!("Pool {pool} has no JSON contents"))?;
    let type_repr = move_value
        .type_
        .with_context(|| format!("Pool {pool} has no type"))?
        .repr;
    let (coin_a, coin_b) = parse_pool_coin_types(&type_repr)?;
    let table_id = contents.position_manager.positions.id;

    let mut positions = Vec::new();
    let mut cursor = None;
    loop {
        let data = graphql
            .run(PositionsQuery::build(PositionsVariables {
                table: Some(SuiAddress(table_id.to_string())),
                checkpoint: Some(snapshot_checkpoint as u64),
                cursor: cursor.clone(),
            }))
            .await?;
        let connection = data
            .address
            .with_context(|| format!("Pool {pool} position table not found"))?
            .dynamic_fields
            .with_context(|| format!("Pool {pool} position table has no dynamic fields"))?;
        for node in connection.nodes {
            let Some(DynamicFieldValue::MoveValue(move_value)) = node.value else {
                continue;
            };
            let Some(node) = move_value.json else { continue };
            let info = node.value;
            positions.push(PositionSnapshot {
                id: info.position_id,
                lower_tick: info.tick_lower_index.tick(),
                upper_tick: info.tick_upper_index.tick(),
                owner: None,
                liquidity: info.liquidity,
            });
        }
        if connection.page_info.has_next_page {
            cursor = connection.page_info.end_cursor;
        } else {
            break;
        }
    }

    let pairs: Vec<(Address, Address)> =
        positions.iter().map(|position| (pool, position.id)).collect();
    let owners =
        resolve_position_owners(graphql, farms_package, &pairs, Some(snapshot_checkpoint as u64))
            .await?;
    for position in &mut positions {
        position.owner = owners.get(&position.id).copied();
    }

    let coin_a_address: Address = coin_a
        .parse()
        .with_context(|| format!("Could not parse coin type {coin_a} to address"))?;
    let coin_b_address: Address = coin_b
        .parse()
        .with_context(|| format!("Could not parse coin type {coin_b} to address"))?;
    let metadata = chain_adapter
        .fetch_tokens_metadata(HashSet::from([coin_a_address, coin_b_address]))
        .await
        .context("Could not fetch token metadata from the chain adapter")?;

    Ok(PoolSnapshot {
        id: pool,
        token_a: token_snapshot(coin_a_address, &metadata)?,
        token_b: token_snapshot(coin_b_address, &metadata)?,
        fee_rate: u256_to_i32(&contents.fee_rate, "fee_rate")?,
        tick_spacing: i32::try_from(contents.tick_spacing)
            .context("Pool tick_spacing overflows i32")?,
        snapshot_checkpoint,
        tick: contents.current_tick_index.tick(),
        sqrt_price: contents.current_sqrt_price,
        positions,
    })
}

fn token_snapshot(address: Address, metadata: &HashMap<Address, Token>) -> Result<TokenSnapshot> {
    let token = metadata
        .get(&address)
        .with_context(|| format!("Chain adapter did not resolve token {address}"))?;
    Ok(TokenSnapshot {
        address,
        decimals: token.decimals,
        symbol: token.symbol.clone(),
        name: token.name.clone(),
    })
}

fn u256_to_i32(value: &SerdeU256, field: &str) -> Result<i32> {
    let value = u64::try_from(value.0)
        .ok()
        .with_context(|| format!("Pool {field} exceeds u64"))?;
    i32::try_from(value).with_context(|| format!("Pool {field} exceeds i32"))
}

fn parse_pool_coin_types(type_repr: &str) -> Result<(String, String)> {
    let inner = type_repr
        .split_once('<')
        .and_then(|(_, rest)| rest.strip_suffix('>'))
        .with_context(|| format!("Pool type {type_repr} has no coin type parameters"))?;
    let (coin_a, coin_b) = inner
        .split_once(',')
        .with_context(|| format!("Pool type {type_repr} does not have two coin types"))?;
    Ok((coin_a.trim().to_owned(), coin_b.trim().to_owned()))
}
