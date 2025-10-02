use anyhow::Context;
use chrono::NaiveDateTime;
use cynic::{QueryBuilder, QueryFragment, QueryVariables};
use tracing::Instrument;

use crate::{clients::gql::GqlClient, gql::aptos_indexer_api_schema as schema};

#[derive(QueryFragment, Debug)]
#[cynic(schema = "aptos-indexer-api", graphql_type = "processor_status")]
struct ProcessorStatus {
    #[cynic(rename = "last_transaction_timestamp")]
    last_transaction_timestamp: Option<NaiveDateTime>,
}

#[derive(QueryVariables, Debug)]
struct ProcessorStatusVariables<'a> {
    processor: &'a str,
}

#[derive(QueryFragment, Debug)]
#[cynic(
    schema = "aptos-indexer-api",
    graphql_type = "query_root",
    variables = "ProcessorStatusVariables"
)]
struct ProcessorStatusQuery {
    #[arguments(where: { processor: { _eq: "tokens" } })]
    #[cynic(rename = "processor_status")]
    processor_status: Vec<ProcessorStatus>,
}

pub async fn check_processor_ready(
    client: &GqlClient,
    timestamp: NaiveDateTime,
    processor: &str,
) -> anyhow::Result<bool> {
    let processor_timestamp = client
        .query(ProcessorStatusQuery::build(ProcessorStatusVariables {
            processor,
        }))
        .in_current_span()
        .await?
        .processor_status
        .first()
        .with_context(|| format!("No processor object for {}", processor))?
        .last_transaction_timestamp
        .with_context(|| format!("No last transaction timestamp attribute on processor status entity for processor {processor}"))?;

    Ok(processor_timestamp >= timestamp)
}
