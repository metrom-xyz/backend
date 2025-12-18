use alloy::primitives::{Bytes, U256};
use anyhow::Context;
use chrono::{DateTime, NaiveDateTime};
use cynic::{QueryBuilder, QueryFragment};
use metrom_commons::types::{
    address::Address,
    serde::{SerdeI256, SerdeU256},
};

use crate::{clients::gql::GqlClient, gql::gmx_v1_subgraph_schema as schema};

pub const MIN_TICK: i32 = -887272;
pub const MAX_TICK: i32 = -MIN_TICK;

pub fn subgraph_fee_to_f64(fee: i32, fee_unit: Option<u32>) -> Option<f64> {
    fee_unit.map(|fee_unit| (fee as f64 / fee_unit as f64) * 100.0)
}

pub fn serde_i256_to_i32(value: SerdeI256) -> anyhow::Result<i32> {
    value
        .0
        .try_into()
        .with_context(|| format!("Could not convert I256 {} to i32", value.0))
}

pub fn serde_u256_to_i32(value: SerdeU256) -> anyhow::Result<i32> {
    value
        .0
        .try_into()
        .with_context(|| format!("Could not convert U256 {} to i32", value.0))
}

pub fn cynic_id_to_address(id: cynic::Id) -> anyhow::Result<Address> {
    id.inner()
        .parse()
        .with_context(|| format!("Could not parse value {} to address", id.inner()))
}

pub fn cynic_id_to_u256(id: cynic::Id) -> anyhow::Result<U256> {
    id.inner()
        .parse()
        .with_context(|| format!("Could not parse value {} to U256", id.inner()))
}

pub fn cynic_id_to_bytes(id: cynic::Id) -> anyhow::Result<Bytes> {
    id.inner()
        .parse()
        .with_context(|| format!("Could not parse value {} to bytes", id.inner()))
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "gmx-v1-subgraph", graphql_type = "_Block_")]
struct Block {
    timestamp: Option<i32>,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "gmx-v1-subgraph", graphql_type = "_Meta_")]
struct Meta {
    block: Block,
}

#[derive(QueryFragment, Debug)]
#[cynic(schema = "gmx-v1-subgraph", graphql_type = "Query")]
struct MetaQuery {
    _meta: Option<Meta>,
}

pub async fn check_subgraph_ready(
    client: &GqlClient,
    timestamp: NaiveDateTime,
) -> anyhow::Result<bool> {
    let subgraph_timestamp = client
        .query(MetaQuery::build(()))
        .await?
        ._meta
        .context("No meta object for subgraph")?
        .block
        .timestamp
        .context("No timestamp attribute on block entity for subgraph")?;
    let subgraph_timestamp = DateTime::from_timestamp(subgraph_timestamp as i64, 0)
        .with_context(|| format!("Could not build date time from timestamp {subgraph_timestamp}"))?
        .naive_utc();

    Ok(subgraph_timestamp >= timestamp)
}
