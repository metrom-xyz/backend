use anyhow::Context;
use chrono::{DateTime, NaiveDateTime};
use cynic::{QueryBuilder, QueryFragment};
use tracing::Instrument;

use crate::{clients::gql::GqlClient, subgraphs::gmx_v1_subgraph_schema as schema};

pub const MIN_TICK: i32 = -887272;
pub const MAX_TICK: i32 = -MIN_TICK;

pub fn convert_i32_subgraph_fee(fee: i32, fee_unit: Option<u32>) -> Option<f64> {
    fee_unit.map(|fee_unit| (fee as f64 / fee_unit as f64) * 100.0)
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
        .in_current_span()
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
